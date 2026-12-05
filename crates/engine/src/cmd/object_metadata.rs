//! Typed object metadata commands (#23211): `object.metadata.get`, `object.metadata.set`,
//! `object.metadata.remove`, `object.metadata.list`, and `object.metadata.find`.
//!
//! Read commands (`get`, `list`, `find`) are marked `.read_only()` so plugins with read-only
//! permissions, dialog hooks, docked panels, and exporters can query metadata safely. Mutations
//! (`set`, `remove`) are undoable, skip geometry evaluation (`.doc_only()`), and leave the
//! document untouched when a call fails or produces no change.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use solidcraft_doc::metadata::{MAX_KEYS, Owner};
use solidcraft_doc::{MetadataEntry, MetadataFlags, MetadataTarget, MetadataValue};

use super::CommandSpec;
use crate::params::{bad, bool_, str_};
use crate::schema::object_metadata::{
    ObjectMetadataEntry, ObjectMetadataFindParams, ObjectMetadataFindResult, ObjectMetadataGetParams, ObjectMetadataGetResult,
    ObjectMetadataListParams, ObjectMetadataListResult, ObjectMetadataMatch, ObjectMetadataRemoveParams, ObjectMetadataRemoveResult,
    ObjectMetadataSetParams, ObjectMetadataSetResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const GET_CONTRACT: TypedContract<ObjectMetadataGetParams> = TypedContract::new();
const LIST_CONTRACT: TypedContract<ObjectMetadataListParams> = TypedContract::new();
const SET_CONTRACT: TypedContract<ObjectMetadataSetParams> = TypedContract::new();
const REMOVE_CONTRACT: TypedContract<ObjectMetadataRemoveParams> = TypedContract::new();
const FIND_CONTRACT: TypedContract<ObjectMetadataFindParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("object.metadata.get", "Get Object Attribute", crate::checked!("object.metadata.get", get))
        .icon("settings")
        .noundo()
        .doc_only()
        .read_only()
        .contract(&GET_CONTRACT)
        .output(output_schema_for::<ObjectMetadataGetResult>)
        .params(
            "target_type: design|component|occurrence|body|feature|sketch|datum, target?: id|name, key: text, effective?: bool → entry|null",
        ),
    CommandSpec::new("object.metadata.list", "List Object Attributes", crate::checked!("object.metadata.list", list))
        .icon("settings")
        .noundo()
        .doc_only()
        .read_only()
        .contract(&LIST_CONTRACT)
        .output(output_schema_for::<ObjectMetadataListResult>)
        .params(
            "target_type: design|component|occurrence|body|feature|sketch|datum, target?: id|name, category?: text, effective?: bool → entries, count",
        ),
    CommandSpec::new("object.metadata.set", "Set Object Attribute", crate::checked!("object.metadata.set", set))
        .icon("settings")
        .doc_only()
        .contract(&SET_CONTRACT)
        .output(output_schema_for::<ObjectMetadataSetResult>)
        .params(
            "target_type: design|component|occurrence|body|feature|sketch|datum, target?: id|name, key: text, value, value_type?: string|int|float|bool|timestamp|json, unit?: text, category?: text, read_only?: bool, force?: bool → entry, changed",
        ),
    CommandSpec::new("object.metadata.remove", "Remove Object Attribute", crate::checked!("object.metadata.remove", remove))
        .icon("delete")
        .doc_only()
        .contract(&REMOVE_CONTRACT)
        .output(output_schema_for::<ObjectMetadataRemoveResult>)
        .params("target_type: design|component|occurrence|body|feature|sketch|datum, target?: id|name, key: text, force?: bool → removed"),
    CommandSpec::new("object.metadata.find", "Find Objects by Attributes", crate::checked!("object.metadata.find", find))
        .icon("search")
        .noundo()
        .doc_only()
        .read_only()
        .contract(&FIND_CONTRACT)
        .output(output_schema_for::<ObjectMetadataFindResult>)
        .params(
            "key?: text, category?: text, value?: any, value_contains?: text, target_types?: [kind], component?: id|name, effective?: bool → matches, count",
        ),
];

fn reply(cmd: &str, r: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(r).map_err(|e| bad(cmd, e.to_string()))
}

fn canonical_target_type(target: &MetadataTarget) -> &'static str {
    match target {
        MetadataTarget::Design => "design",
        MetadataTarget::Component(_) => "component",
        MetadataTarget::Occurrence(_) => "occurrence",
        MetadataTarget::Body(_) => "body",
        MetadataTarget::Feature(_) => "feature",
    }
}

fn canonical_target_value(target: &MetadataTarget) -> Value {
    match target {
        MetadataTarget::Design => Value::Null,
        MetadataTarget::Component(id) | MetadataTarget::Occurrence(id) | MetadataTarget::Feature(id) => json!(id),
        MetadataTarget::Body(name) => json!(name),
    }
}

fn entry_to_json(entry: &MetadataEntry, inherited: bool) -> Result<ObjectMetadataEntry> {
    let value = serde_json::to_value(&entry.value).map_err(|e| bad("object.metadata", e.to_string()))?;
    Ok(ObjectMetadataEntry { key: entry.key.clone(), category: entry.category.clone(), value, read_only: entry.flags.read_only, inherited })
}

fn resolve_component_id(s: &Session, v: &Value, cmd: &str) -> Result<u64> {
    if let Some(id) = v.as_u64() {
        if id == 0 || s.doc.components.iter().any(|c| c.id == id) {
            return Ok(id);
        }
        return Err(bad(cmd, format!("component `{id}` not found")));
    }
    if let Some(name) = v.as_str() {
        if name.eq_ignore_ascii_case("root") || name == s.doc.name {
            return Ok(0);
        }
        if let Some(c) = s.doc.components.iter().find(|c| c.name == name) {
            return Ok(c.id);
        }
        if let Ok(id) = name.parse::<u64>()
            && (id == 0 || s.doc.components.iter().any(|c| c.id == id))
        {
            return Ok(id);
        }
        return Err(bad(cmd, format!("component `{name}` not found")));
    }
    Err(bad(cmd, "`target` for component must be an id or name"))
}

fn resolve_occurrence_id(s: &Session, v: &Value, cmd: &str) -> Result<u64> {
    if let Some(id) = v.as_u64() {
        if s.doc.occurrences.iter().any(|o| o.id == id) {
            return Ok(id);
        }
        return Err(bad(cmd, format!("occurrence `{id}` not found")));
    }
    if let Some(name) = v.as_str() {
        if let Some(o) = s.doc.occurrences.iter().find(|o| o.name == name) {
            return Ok(o.id);
        }
        if let Ok(id) = name.parse::<u64>()
            && s.doc.occurrences.iter().any(|o| o.id == id)
        {
            return Ok(id);
        }
        return Err(bad(cmd, format!("occurrence `{name}` not found")));
    }
    Err(bad(cmd, "`target` for occurrence must be an id or name"))
}

fn resolve_feature_id(s: &Session, v: &Value, cmd: &str) -> Result<u64> {
    if let Some(id) = v.as_u64() {
        if s.doc.feature(id).is_some() {
            return Ok(id);
        }
        return Err(bad(cmd, format!("feature `{id}` not found")));
    }
    if let Some(name) = v.as_str() {
        if let Some(f) = s.doc.features.iter().find(|f| f.name == name) {
            return Ok(f.id);
        }
        if let Ok(id) = name.parse::<u64>()
            && s.doc.feature(id).is_some()
        {
            return Ok(id);
        }
        return Err(bad(cmd, format!("feature `{name}` not found")));
    }
    Err(bad(cmd, "`target` for feature must be an id or name"))
}

fn resolve_target(s: &Session, p: &Value, cmd: &str) -> Result<MetadataTarget> {
    let kind = str_(p, "target_type").ok_or_else(|| bad(cmd, "`target_type` is required"))?;
    let target = p.get("target").filter(|v| !v.is_null());
    match kind {
        "design" => Ok(MetadataTarget::Design),
        "component" => {
            let v = target.ok_or_else(|| bad(cmd, "`target` is required for `component`"))?;
            Ok(MetadataTarget::Component(resolve_component_id(s, v, cmd)?))
        }
        "occurrence" => {
            let v = target.ok_or_else(|| bad(cmd, "`target` is required for `occurrence`"))?;
            Ok(MetadataTarget::Occurrence(resolve_occurrence_id(s, v, cmd)?))
        }
        "body" => {
            let v = target.ok_or_else(|| bad(cmd, "`target` is required for `body`"))?;
            let name = v.as_str().filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "`target` for body must be a non-empty body name"))?;
            Ok(MetadataTarget::Body(name.to_string()))
        }
        "feature" | "sketch" | "datum" => {
            let v = target.ok_or_else(|| bad(cmd, format!("`target` is required for `{kind}`")))?;
            Ok(MetadataTarget::Feature(resolve_feature_id(s, v, cmd)?))
        }
        other => Err(bad(cmd, format!("unknown `target_type` `{other}`; expected design, component, occurrence, body, feature, sketch, or datum"))),
    }
}

fn parse_metadata_value(p: &Value, cmd: &str) -> Result<MetadataValue> {
    let raw = p.get("value").ok_or_else(|| bad(cmd, "`value` is required"))?;
    let unit =
        p.get("unit").filter(|v| !v.is_null()).map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad(cmd, "`unit` must be text"))).transpose()?;

    if let Some(vt) = str_(p, "value_type") {
        return match vt {
            "string" => {
                let s = raw.as_str().ok_or_else(|| bad(cmd, "`value` must be a string for `value_type: \"string\"`"))?;
                Ok(MetadataValue::string(s))
            }
            "int" => {
                let i = raw.as_i64().ok_or_else(|| bad(cmd, "`value` must be an integer for `value_type: \"int\"`"))?;
                Ok(MetadataValue::int(i))
            }
            "float" => {
                let f = raw.as_f64().ok_or_else(|| bad(cmd, "`value` must be a number for `value_type: \"float\"`"))?;
                Ok(MetadataValue::Float { value: f, unit })
            }
            "bool" => {
                let b = raw.as_bool().ok_or_else(|| bad(cmd, "`value` must be a boolean for `value_type: \"bool\"`"))?;
                Ok(MetadataValue::bool(b))
            }
            "timestamp" => {
                let s = raw.as_str().ok_or_else(|| bad(cmd, "`value` must be an RFC 3339 string for `value_type: \"timestamp\"`"))?;
                Ok(MetadataValue::timestamp(s))
            }
            "json" => Ok(MetadataValue::json(raw.clone())),
            other => Err(bad(cmd, format!("unknown `value_type` `{other}`; expected string, int, float, bool, timestamp, or json"))),
        };
    }

    // If `value_type` is omitted, check if `value` is already a tagged `MetadataValue` object.
    if raw.is_object()
        && raw.get("type").and_then(Value::as_str).is_some()
        && let Ok(mut parsed) = serde_json::from_value::<MetadataValue>(raw.clone())
    {
        if let MetadataValue::Float { unit: ref mut u, .. } = parsed
            && u.is_none()
            && unit.is_some()
        {
            *u = unit;
        }
        return Ok(parsed);
    }

    // Otherwise infer from the JSON scalar/composite type.
    if let Some(u) = unit {
        let f = raw.as_f64().ok_or_else(|| bad(cmd, "`unit` can only be used with a numeric `value`"))?;
        return Ok(MetadataValue::float_with_unit(f, u));
    }
    Ok(MetadataValue::from_legacy_json(raw.clone()))
}

fn legacy_json_from_typed(v: &MetadataValue) -> Value {
    match v {
        MetadataValue::String { value } => Value::String(value.clone()),
        MetadataValue::Int { value } => json!(value),
        MetadataValue::Float { value, .. } => json!(value),
        MetadataValue::Bool { value } => Value::Bool(*value),
        MetadataValue::Timestamp { value } => Value::String(value.clone()),
        MetadataValue::Json { value } => value.clone(),
    }
}

fn read_entries(s: &Session, target: &MetadataTarget, effective: bool) -> Vec<(MetadataEntry, bool)> {
    match target {
        MetadataTarget::Occurrence(id) if effective => {
            let Some(occ) = s.doc.occurrences.iter().find(|o| o.id == *id) else {
                return Vec::new();
            };
            let base = s.doc.object_metadata(&MetadataTarget::Component(occ.component)).unwrap_or_default();
            let merged = occ.metadata.merged_over(&base);
            merged.entries().map(|e| (e.clone(), !occ.metadata.contains_key(&e.key))).collect()
        }
        _ => s.doc.object_metadata(target).unwrap_or_default().entries().map(|e| (e.clone(), false)).collect(),
    }
}

fn get(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "object.metadata.get";
    let target = resolve_target(s, p, cmd)?;
    let key = str_(p, "key").ok_or_else(|| bad(cmd, "`key` must be text"))?;
    let effective = bool_(p, "effective").unwrap_or(false);

    let found = read_entries(s, &target, effective).into_iter().find(|(e, _)| e.key == key);
    let entry = match found {
        Some((e, inherited)) => Some(entry_to_json(&e, inherited)?),
        None => None,
    };

    reply(
        cmd,
        ObjectMetadataGetResult {
            target_type: canonical_target_type(&target).to_string(),
            target: canonical_target_value(&target),
            key: key.to_string(),
            entry,
            param_warnings: Vec::new(),
        },
    )
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "object.metadata.list";
    let target = resolve_target(s, p, cmd)?;
    let category = p.get("category").filter(|v| !v.is_null()).map(|v| v.as_str().ok_or_else(|| bad(cmd, "`category` must be text"))).transpose()?;
    let effective = bool_(p, "effective").unwrap_or(false);

    let mut entries = Vec::new();
    for (e, inherited) in read_entries(s, &target, effective) {
        if let Some(cat) = category
            && e.category.as_deref() != Some(cat)
        {
            continue;
        }
        entries.push(entry_to_json(&e, inherited)?);
    }
    let count = entries.len();
    reply(
        cmd,
        ObjectMetadataListResult {
            target_type: canonical_target_type(&target).to_string(),
            target: canonical_target_value(&target),
            entries,
            count,
            param_warnings: Vec::new(),
        },
    )
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "object.metadata.set";
    let target = resolve_target(s, p, cmd)?;
    let key = str_(p, "key").ok_or_else(|| bad(cmd, "`key` must be text"))?;
    let value = parse_metadata_value(p, cmd)?;
    let category = p
        .get("category")
        .filter(|v| !v.is_null())
        .map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad(cmd, "`category` must be text")))
        .transpose()?;
    let read_only = bool_(p, "read_only").unwrap_or(false);
    let force = bool_(p, "force").unwrap_or(false);

    let entry = MetadataEntry { key: key.to_string(), category, value, flags: MetadataFlags { read_only } };
    entry.validate().map_err(|e| bad(cmd, e.to_string()))?;

    let changed = match &target {
        MetadataTarget::Design => {
            let mut next = s.doc.metadata.clone();
            let raw = legacy_json_from_typed(&entry.value);
            let ch = next.set(Owner::Design, &entry.key, raw).map_err(|e| bad(cmd, e.to_string()))?;
            if ch {
                s.doc_mut().metadata = next;
            }
            ch
        }
        MetadataTarget::Component(0) => {
            let mut next = s.doc.metadata.clone();
            let raw = legacy_json_from_typed(&entry.value);
            let ch = next.set(Owner::Design, &entry.key, raw).map_err(|e| bad(cmd, e.to_string()))?;
            if ch {
                s.doc_mut().metadata = next;
            }
            ch
        }
        MetadataTarget::Component(id) => {
            let idx = s.doc.components.iter().position(|c| c.id == *id).ok_or_else(|| bad(cmd, format!("component `{id}` not found")))?;
            let Some(comp) = s.doc.components.get(idx) else {
                return Err(bad(cmd, format!("component `{id}` not found")));
            };
            let mut next = comp.metadata.clone();
            let raw = legacy_json_from_typed(&entry.value);
            let ch = next.set(Owner::Component, &entry.key, raw).map_err(|e| bad(cmd, e.to_string()))?;
            if ch && let Some(c) = s.doc_mut().components.get_mut(idx) {
                c.metadata = next;
            }
            ch
        }
        MetadataTarget::Occurrence(id) => {
            let idx = s.doc.occurrences.iter().position(|o| o.id == *id).ok_or_else(|| bad(cmd, format!("occurrence `{id}` not found")))?;
            let Some(occ) = s.doc.occurrences.get(idx) else {
                return Err(bad(cmd, format!("occurrence `{id}` not found")));
            };
            let mut next = occ.metadata.clone();
            let ch = if force { next.set_force(entry.clone()) } else { next.set(entry.clone()) }.map_err(|e| bad(cmd, e.to_string()))?;
            if ch && let Some(o) = s.doc_mut().occurrences.get_mut(idx) {
                o.metadata = next;
            }
            ch
        }
        MetadataTarget::Body(name) => {
            let mut next = s.doc.body_metadata.get(name).cloned().unwrap_or_default();
            let ch = if force { next.set_force(entry.clone()) } else { next.set(entry.clone()) }.map_err(|e| bad(cmd, e.to_string()))?;
            if ch {
                s.doc_mut().body_metadata.insert(name.clone(), next);
            }
            ch
        }
        MetadataTarget::Feature(id) => {
            let Some(f) = s.doc.feature(*id) else {
                return Err(bad(cmd, format!("feature `{id}` not found")));
            };
            let mut next = f.metadata.clone();
            let ch = if force { next.set_force(entry.clone()) } else { next.set(entry.clone()) }.map_err(|e| bad(cmd, e.to_string()))?;
            if ch && let Some(f_mut) = s.doc_mut().feature_mut(*id) {
                f_mut.metadata = next;
            }
            ch
        }
    };

    reply(
        cmd,
        ObjectMetadataSetResult {
            target_type: canonical_target_type(&target).to_string(),
            target: canonical_target_value(&target),
            key: entry.key.clone(),
            changed,
            entry: entry_to_json(&entry, false)?,
            param_warnings: Vec::new(),
        },
    )
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "object.metadata.remove";
    let target = resolve_target(s, p, cmd)?;
    let key = str_(p, "key").ok_or_else(|| bad(cmd, "`key` must be text"))?;
    let force = bool_(p, "force").unwrap_or(false);

    let removed = match &target {
        MetadataTarget::Design | MetadataTarget::Component(0) => {
            if s.doc.metadata.get(key).is_some() {
                s.doc_mut().metadata.remove(key);
                true
            } else {
                false
            }
        }
        MetadataTarget::Component(id) => {
            let idx = s.doc.components.iter().position(|c| c.id == *id).ok_or_else(|| bad(cmd, format!("component `{id}` not found")))?;
            if s.doc.components.get(idx).and_then(|c| c.metadata.get(key)).is_some() {
                if let Some(c) = s.doc_mut().components.get_mut(idx) {
                    c.metadata.remove(key);
                }
                true
            } else {
                false
            }
        }
        MetadataTarget::Occurrence(id) => {
            let idx = s.doc.occurrences.iter().position(|o| o.id == *id).ok_or_else(|| bad(cmd, format!("occurrence `{id}` not found")))?;
            let Some(occ) = s.doc.occurrences.get(idx) else {
                return Err(bad(cmd, format!("occurrence `{id}` not found")));
            };
            let mut next = occ.metadata.clone();
            let rem = if force { next.remove_force(key) } else { next.remove(key).map_err(|e| bad(cmd, e.to_string()))? };
            if rem && let Some(o) = s.doc_mut().occurrences.get_mut(idx) {
                o.metadata = next;
            }
            rem
        }
        MetadataTarget::Body(name) => {
            if let Some(existing) = s.doc.body_metadata.get(name) {
                let mut next = existing.clone();
                let rem = if force { next.remove_force(key) } else { next.remove(key).map_err(|e| bad(cmd, e.to_string()))? };
                if rem {
                    if next.is_empty() {
                        s.doc_mut().body_metadata.remove(name);
                    } else {
                        s.doc_mut().body_metadata.insert(name.clone(), next);
                    }
                }
                rem
            } else {
                false
            }
        }
        MetadataTarget::Feature(id) => {
            let Some(f) = s.doc.feature(*id) else {
                return Err(bad(cmd, format!("feature `{id}` not found")));
            };
            let mut next = f.metadata.clone();
            let rem = if force { next.remove_force(key) } else { next.remove(key).map_err(|e| bad(cmd, e.to_string()))? };
            if rem && let Some(f_mut) = s.doc_mut().feature_mut(*id) {
                f_mut.metadata = next;
            }
            rem
        }
    };

    reply(
        cmd,
        ObjectMetadataRemoveResult {
            target_type: canonical_target_type(&target).to_string(),
            target: canonical_target_value(&target),
            key: key.to_string(),
            removed,
            param_warnings: Vec::new(),
        },
    )
}

fn value_matches_exact(v: &MetadataValue, needle: &Value) -> bool {
    match v {
        MetadataValue::String { value } | MetadataValue::Timestamp { value } => needle.as_str() == Some(value.as_str()),
        MetadataValue::Int { value } => needle.as_i64() == Some(*value),
        MetadataValue::Float { value, .. } => needle.as_f64().is_some_and(|n| (n - value).abs() <= 1e-12),
        MetadataValue::Bool { value } => needle.as_bool() == Some(*value),
        MetadataValue::Json { value } => value == needle,
    }
}

fn value_contains_text(entry: &MetadataEntry, needle_lower: &str) -> bool {
    if entry.key.to_lowercase().contains(needle_lower) {
        return true;
    }
    if let Some(cat) = &entry.category
        && cat.to_lowercase().contains(needle_lower)
    {
        return true;
    }
    match &entry.value {
        MetadataValue::String { value } | MetadataValue::Timestamp { value } => value.to_lowercase().contains(needle_lower),
        MetadataValue::Int { value } => value.to_string().contains(needle_lower),
        MetadataValue::Float { value, unit } => {
            value.to_string().contains(needle_lower) || unit.as_deref().is_some_and(|u| u.to_lowercase().contains(needle_lower))
        }
        MetadataValue::Bool { value } => value.to_string().contains(needle_lower),
        MetadataValue::Json { value } => serde_json::to_string(value).is_ok_and(|s| s.to_lowercase().contains(needle_lower)),
    }
}

fn find(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "object.metadata.find";
    let key_filter = p.get("key").filter(|v| !v.is_null()).map(|v| v.as_str().ok_or_else(|| bad(cmd, "`key` must be text"))).transpose()?;
    let cat_filter = p.get("category").filter(|v| !v.is_null()).map(|v| v.as_str().ok_or_else(|| bad(cmd, "`category` must be text"))).transpose()?;
    let val_filter = p.get("value").filter(|v| !v.is_null());
    let contains_filter = p
        .get("value_contains")
        .filter(|v| !v.is_null())
        .map(|v| v.as_str().map(str::to_lowercase).ok_or_else(|| bad(cmd, "`value_contains` must be text")))
        .transpose()?;
    let effective = bool_(p, "effective").unwrap_or(false);

    let scope_comp = p.get("component").filter(|v| !v.is_null()).map(|v| resolve_component_id(s, v, cmd)).transpose()?;

    let allowed_types: Option<BTreeSet<&'static str>> = match p.get("target_types").filter(|v| !v.is_null()) {
        None => None,
        Some(Value::Array(arr)) if arr.len() <= MAX_KEYS => {
            let mut set = BTreeSet::new();
            for item in arr {
                let kind = item.as_str().ok_or_else(|| bad(cmd, "`target_types` entries must be strings"))?;
                let canon = match kind {
                    "design" => "design",
                    "component" => "component",
                    "occurrence" => "occurrence",
                    "body" => "body",
                    "feature" => "feature",
                    "sketch" => "sketch",
                    "datum" => "datum",
                    other => return Err(bad(cmd, format!("unknown target type `{other}` in `target_types`"))),
                };
                set.insert(canon);
            }
            Some(set)
        }
        _ => return Err(bad(cmd, "`target_types` must be an array of target kind strings")),
    };

    let want = |kind: &str| allowed_types.as_ref().is_none_or(|set| set.contains(kind));

    let mut matches = Vec::new();
    let mut push_from = |target: MetadataTarget, name: String, entries: Vec<(MetadataEntry, bool)>| -> Result<()> {
        for (entry, inherited) in entries {
            if let Some(k) = key_filter
                && entry.key != k
            {
                continue;
            }
            if let Some(c) = cat_filter
                && entry.category.as_deref() != Some(c)
            {
                continue;
            }
            if let Some(v) = val_filter
                && !value_matches_exact(&entry.value, v)
            {
                continue;
            }
            if let Some(sub) = &contains_filter
                && !value_contains_text(&entry, sub)
            {
                continue;
            }
            matches.push(ObjectMetadataMatch {
                target_type: canonical_target_type(&target).to_string(),
                target: canonical_target_value(&target),
                name: name.clone(),
                entry: entry_to_json(&entry, inherited)?,
            });
        }
        Ok(())
    };

    if want("design") && scope_comp.is_none_or(|c| c == 0) {
        let map = s.doc.metadata.to_metadata_map();
        let entries: Vec<_> = map.entries().map(|e| (e.clone(), false)).collect();
        push_from(MetadataTarget::Design, s.doc.name.clone(), entries)?;
    }

    if want("component") {
        for comp in &s.doc.components {
            if scope_comp.is_some_and(|sc| sc != comp.id) {
                continue;
            }
            let map = comp.metadata.to_metadata_map();
            let entries: Vec<_> = map.entries().map(|e| (e.clone(), false)).collect();
            push_from(MetadataTarget::Component(comp.id), comp.name.clone(), entries)?;
        }
    }

    if want("occurrence") {
        for occ in &s.doc.occurrences {
            if scope_comp.is_some_and(|sc| sc != occ.parent && sc != occ.component) {
                continue;
            }
            let target = MetadataTarget::Occurrence(occ.id);
            let entries = read_entries(s, &target, effective);
            push_from(target, occ.name.clone(), entries)?;
        }
    }

    if want("body") {
        for (body_name, map) in &s.doc.body_metadata {
            if let Some(sc) = scope_comp {
                let owner = s.doc.body_components.get(body_name).copied().unwrap_or(0);
                if owner != sc {
                    continue;
                }
            }
            let entries: Vec<_> = map.entries().map(|e| (e.clone(), false)).collect();
            push_from(MetadataTarget::Body(body_name.clone()), body_name.clone(), entries)?;
        }
    }

    if want("feature") || want("sketch") || want("datum") {
        for feat in &s.doc.features {
            if scope_comp.is_some_and(|sc| sc != feat.component) {
                continue;
            }
            if feat.metadata.is_empty() {
                continue;
            }
            if let Some(set) = &allowed_types {
                let is_sketch = matches!(feat.kind, solidcraft_doc::FeatureKind::Sketch { .. });
                let is_datum = matches!(
                    feat.kind,
                    solidcraft_doc::FeatureKind::ConstructionPlane { .. }
                        | solidcraft_doc::FeatureKind::ConstructionAxis { .. }
                        | solidcraft_doc::FeatureKind::ConstructionPoint { .. }
                );
                let matched = set.contains("feature") || (is_sketch && set.contains("sketch")) || (is_datum && set.contains("datum"));
                if !matched {
                    continue;
                }
            }
            let entries: Vec<_> = feat.metadata.entries().map(|e| (e.clone(), false)).collect();
            push_from(MetadataTarget::Feature(feat.id), feat.name.clone(), entries)?;
        }
    }

    let count = matches.len();
    reply(cmd, ObjectMetadataFindResult { matches, count, param_warnings: Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        match s.execute(id, &p) {
            Ok(v) => v,
            Err(e) => panic!("{id} {p}: {e}"),
        }
    }

    #[test]
    fn crud_undo_redo_and_read_only_across_targets() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 5, "body_name": "Board1"}));
        run(&mut s, "component.create", json!({"name": "Cabinet"}));
        let comp_id = s.doc.components.iter().find(|c| c.name == "Cabinet").unwrap().id;
        let occ_id = s.doc.occurrences.iter().find(|o| o.component == comp_id).unwrap().id;
        let feat_id = s.doc.features[0].id;

        // Body metadata (woodworking acceptance case from #23211).
        let set_body = run(
            &mut s,
            "object.metadata.set",
            json!({
                "target_type": "body",
                "target": "Board1",
                "key": "woodwork",
                "value_type": "json",
                "value": {"role": "board", "cabinet": "Base 1"},
                "category": "com.example.woodwork"
            }),
        );
        assert_eq!(set_body["changed"], true);

        // No-op set does not create a change.
        let noop = run(
            &mut s,
            "object.metadata.set",
            json!({
                "target_type": "body",
                "target": "Board1",
                "key": "woodwork",
                "value_type": "json",
                "value": {"role": "board", "cabinet": "Base 1"},
                "category": "com.example.woodwork"
            }),
        );
        assert_eq!(noop["changed"], false);

        // Undo removes the body metadata; redo restores it.
        run(&mut s, "edit.undo", json!({}));
        assert!(run(&mut s, "object.metadata.get", json!({"target_type": "body", "target": "Board1", "key": "woodwork"}))["entry"].is_null());
        run(&mut s, "edit.redo", json!({}));
        let got = run(&mut s, "object.metadata.get", json!({"target_type": "body", "target": "Board1", "key": "woodwork"}));
        assert_eq!(got["entry"]["value"]["value"]["role"], "board");
        assert_eq!(got["entry"]["category"], "com.example.woodwork");

        // Component metadata + occurrence override + effective read.
        run(&mut s, "object.metadata.set", json!({"target_type": "component", "target": comp_id, "key": "part_number", "value": "CAB-100"}));
        run(
            &mut s,
            "object.metadata.set",
            json!({"target_type": "occurrence", "target": occ_id, "key": "ref_des", "value": "U14", "read_only": true}),
        );
        let eff_list = run(&mut s, "object.metadata.list", json!({"target_type": "occurrence", "target": occ_id, "effective": true}));
        assert_eq!(eff_list["count"], 2);
        let eff_pn =
            run(&mut s, "object.metadata.get", json!({"target_type": "occurrence", "target": occ_id, "key": "part_number", "effective": true}));
        assert_eq!(eff_pn["entry"]["inherited"], true);
        assert_eq!(eff_pn["entry"]["value"]["value"], "CAB-100");

        // Read-only protection requires force: true.
        assert!(s.execute("object.metadata.set", &json!({"target_type": "occurrence", "target": occ_id, "key": "ref_des", "value": "U15"})).is_err());
        assert!(s.execute("object.metadata.remove", &json!({"target_type": "occurrence", "target": occ_id, "key": "ref_des"})).is_err());
        let forced = run(
            &mut s,
            "object.metadata.set",
            json!({"target_type": "occurrence", "target": occ_id, "key": "ref_des", "value": "U15", "force": true}),
        );
        assert_eq!(forced["changed"], true);

        // Feature metadata + timeline.inspect returns it in one read (#23211).
        run(&mut s, "object.metadata.set", json!({"target_type": "feature", "target": feat_id, "key": "cam.pass", "value": "roughing"}));
        let inspected = run(&mut s, "timeline.inspect", json!({"feature": feat_id}));
        assert_eq!(inspected["metadata"]["cam.pass"]["value"]["value"], "roughing");

        // Find across targets by key, category, and substring.
        let by_cat = run(&mut s, "object.metadata.find", json!({"category": "com.example.woodwork"}));
        assert_eq!(by_cat["count"], 1);
        assert_eq!(by_cat["matches"][0]["target_type"], "body");
        assert_eq!(by_cat["matches"][0]["target"], "Board1");

        let by_sub = run(&mut s, "object.metadata.find", json!({"value_contains": "rough"}));
        assert_eq!(by_sub["count"], 1);
        assert_eq!(by_sub["matches"][0]["target_type"], "feature");

        // Remove cleans up empty body map.
        let rem = run(&mut s, "object.metadata.remove", json!({"target_type": "body", "target": "Board1", "key": "woodwork"}));
        assert_eq!(rem["removed"], true);
        assert!(!s.doc.body_metadata.contains_key("Board1"));
    }

    #[test]
    fn read_commands_have_read_effect() {
        for id in ["object.metadata.get", "object.metadata.list", "object.metadata.find"] {
            let spec = COMMANDS.iter().find(|c| c.id == id).unwrap();
            assert_eq!(spec.effect, craft_plugin::Effect::Read, "{id}");
        }
        for id in ["object.metadata.set", "object.metadata.remove"] {
            let spec = COMMANDS.iter().find(|c| c.id == id).unwrap();
            assert_eq!(spec.effect, craft_plugin::Effect::Edit, "{id}");
        }
    }
}
