//! Save symmetric Thicken selections with distinct source and inner skin names.
//! Older designs with numbered offset skins are rewritten to the same exact faces.
//! The last release warns about the newer format and keeps fields it cannot read.
use serde_json::Value;
use std::collections::BTreeMap;

pub fn step(v: &mut Value) -> crate::Result<()> {
    // The rename shipped without a format bump. Gate on retired reference shapes,
    // including rigid-copy suffixes, rather than guessing a release version.
    fn old_skin(s: &str) -> bool {
        let base = s.split('@').next().unwrap_or(s);
        base.starts_with('F') && base.contains(":inner(") && (base.ends_with(")#1") || base.ends_with(")#2"))
    }
    fn contains(v: &Value) -> bool {
        match v {
            Value::String(s) => old_skin(s),
            Value::Array(a) => a.iter().any(contains),
            Value::Object(o) => o.values().any(contains),
            _ => false,
        }
    }
    if !v.get("features").is_some_and(contains) {
        return Ok(());
    }
    // Deserialize directly: calling the public reader here would reenter upgrades.
    let Ok(mut doc) = serde_json::from_value::<crate::Document>(v.clone()) else {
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
                        if old_skin(old) {
                            renamed.insert(old.clone(), current.clone());
                        }
                    }
                }
            }
        }
        fn rewrite(v: &mut Value, map: &BTreeMap<String, String>, available: &std::collections::BTreeSet<String>) {
            match v {
                Value::String(s) => {
                    let (base, suffix) = s.split_once('@').map_or((s.as_str(), String::new()), |(b, rest)| (b, format!("@{rest}")));
                    if let Some(new) = map.get(base) {
                        let new = format!("{new}{suffix}");
                        if available.contains(&new) {
                            *s = new;
                        }
                    }
                }
                Value::Array(a) => a.iter_mut().for_each(|v| rewrite(v, map, available)),
                Value::Object(o) => o.values_mut().for_each(|v| rewrite(v, map, available)),
                _ => {}
            }
        }
        if !v.get("features").and_then(Value::as_array).and_then(|a| a.get(index)).is_some_and(contains) {
            continue;
        }
        let available = before.bodies.iter().flat_map(|b| crate::naming::names(b).faces.as_ref().clone()).collect();
        if let Some(feature) = v.get_mut("features").and_then(Value::as_array_mut).and_then(|a| a.get_mut(index)) {
            rewrite(feature, &renamed, &available);
            if let (Ok(updated), Some(slot)) = (serde_json::from_value(feature.clone()), doc.features.get_mut(index)) {
                *slot = updated;
                model.evaluate(&doc);
            }
        }
    }
    Ok(())
}
