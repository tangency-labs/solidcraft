//! Shared history rebuild for retired symmetric Thicken skin references.
use serde_json::Value;
use std::collections::BTreeMap;

type SplitInstance = fn(&str) -> (&str, String);

// The released migration keeps its original parser; later steps can repair names
// it could not recognise without changing which references v85 rewrites.
pub(crate) fn migrate(v: &mut Value, split: SplitInstance) -> crate::Result<()> {
    // The rename shipped without a format bump. Gate on retired reference shapes,
    // including rigid-copy suffixes, rather than guessing a release version.
    fn old_skin(s: &str, split: SplitInstance) -> bool {
        let (base, _) = split(s);
        base.starts_with('F') && base.contains(":inner(") && (base.ends_with(")#1") || base.ends_with(")#2"))
    }
    fn contains(v: &Value, split: SplitInstance) -> bool {
        match v {
            Value::String(s) => old_skin(s, split),
            Value::Array(a) => a.iter().any(|v| contains(v, split)),
            Value::Object(o) => o.values().any(|v| contains(v, split)),
            _ => false,
        }
    }
    if !v.get("features").is_some_and(|v| contains(v, split)) {
        return Ok(());
    }
    // Deserialize directly: calling the public reader here would reenter upgrades.
    let Ok(mut doc) = crate::format::deserialize_document_value(v) else {
        return Ok(());
    };
    let mut model = crate::Model::new();
    let mut renamed = BTreeMap::<String, String>::new();
    let count = doc.features.len();
    model.evaluate(&doc);
    for index in 0..count {
        let Some(feature) = doc.features.get(index) else {
            break;
        };
        let id = feature.id;
        let before = model.state_before(id);
        // Build mappings from exact Thicken history, before a later feature can
        // consume either skin. Names on copies retain the same instance suffix.
        for body in &before.bodies {
            if let Some(names) = crate::naming::retired_thicken_skins(body) {
                for (current, info) in names.faces.iter().zip(&names.info) {
                    for old in &info.synonyms {
                        if old_skin(old, split) {
                            renamed.insert(old.clone(), current.clone());
                        }
                    }
                }
            }
        }
        if !v.get("features").and_then(Value::as_array).and_then(|a| a.get(index)).is_some_and(|v| contains(v, split)) {
            continue;
        }
        let available = before.bodies.iter().flat_map(|b| crate::naming::names(b).faces.as_ref().clone()).collect();
        if let Some(feature) = v.get_mut("features").and_then(Value::as_array_mut).and_then(|a| a.get_mut(index)) {
            rewrite(feature, &renamed, &available, split);
            if let (Some(updated), Some(slot)) = (
                serde_json::to_string(feature)
                    .ok()
                    .and_then(|s| crate::json_budget::from_str_bounded_typed::<crate::Feature>(&s, crate::json_budget::MAX_VALUE_MEMORY_BYTES).ok()),
                doc.features.get_mut(index),
            ) {
                *slot = updated;
                model.evaluate(&doc);
            }
        }
    }
    Ok(())
}

pub(crate) fn rewrite(v: &mut Value, map: &BTreeMap<String, String>, available: &std::collections::BTreeSet<String>, split: SplitInstance) {
    match v {
        Value::String(s) => {
            let (base, suffix) = split(s);
            if let Some(new) = map.get(base) {
                let new = format!("{new}{suffix}");
                if available.contains(&new) {
                    *s = new;
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| rewrite(v, map, available, split)),
        Value::Object(o) => o.values_mut().for_each(|v| rewrite(v, map, available, split)),
        _ => {}
    }
}
