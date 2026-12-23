//! Each Normal Rib and Web saves its own `normal_extend` choice. Older tools could
//! leave an ignored `extend` flag after switching direction, even in a file that already
//! contains extended walls. Clear it on upgrade. Only `normal_extend` lengthens a Normal
//! wall. The previous release warns about the new format and keeps the new field on
//! save, but draws a normal wall only as far as its sketch ends.
use serde_json::Value;

// Both Rib and Web use the same feature type. The reader can skip every
// other feature without loading the complete design for this migration.
pub const EACH_FEATURE: &[&str] = &["rib"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    if let Some(Value::Array(features)) = v.get_mut("features") {
        for feature in features.iter_mut().filter_map(Value::as_object_mut) {
            if feature.get("type").and_then(Value::as_str).is_some_and(|kind| EACH_FEATURE.contains(&kind))
                && feature.get("normal").and_then(Value::as_bool) == Some(true)
                && feature.get("extend").and_then(Value::as_bool) == Some(true)
            {
                feature.remove("extend");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn only_a_previously_ignored_extension_is_removed() {
        let mut v = json!({"features": [
            {"type": "rib", "normal": true, "extend": true},
            {"type": "rib", "web": true, "normal": true, "extend": true},
            {"type": "rib", "normal": true, "normal_extend": true},
            {"type": "rib", "extend": true},
            {"type": "another", "normal": true, "extend": true}
        ]});
        let mut streamed = v.clone();
        for feature in streamed["features"].as_array_mut().unwrap() {
            if super::EACH_FEATURE.iter().any(|word| feature.to_string().contains(word)) {
                let mut one = json!({"features": [feature]});
                super::step(&mut one).unwrap();
                *feature = one["features"][0].take();
            }
        }
        super::step(&mut v).unwrap();
        assert_eq!(streamed, v);
        assert_eq!(
            v["features"],
            json!([
                {"type": "rib", "normal": true},
                {"type": "rib", "web": true, "normal": true},
                {"type": "rib", "normal": true, "normal_extend": true},
                {"type": "rib", "extend": true},
                {"type": "another", "normal": true, "extend": true}
            ])
        );
    }
}
