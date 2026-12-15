//! Keep automatic projection names paired with their certified attachment after the pre-14
//! name migration. Older designs retain their attachment and its projected outline. The last
//! release opens newer designs with a warning and preserves fields it cannot read.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        if feature.get("type").and_then(Value::as_str) != Some("sketch") {
            continue;
        }
        let Some(target) = feature.pointer("/plane/anchor/target") else { continue };
        // Only a certified attachment can supply the exact name; an ordinary old face name
        // must retain its legacy lookup semantics.
        if !target.get("certificate").is_some_and(Value::is_object) {
            continue;
        }
        let (Some(name), Some(body)) = (target.get("name").and_then(Value::as_str), target.get("body").and_then(Value::as_str)) else { continue };
        let (name, body) = (name.to_owned(), body.to_owned());
        for link in feature.pointer_mut("/sketch/links").and_then(Value::as_array_mut).into_iter().flatten() {
            if link.get("auto_face").and_then(Value::as_bool) == Some(true)
                && link.pointer("/source/type").and_then(Value::as_str) == Some("face")
                && link.pointer("/source/body").and_then(Value::as_str) == Some(body.as_str())
                && link.get("face_name").and_then(Value::as_str).and_then(|s| s.strip_prefix('?')) == Some(name.as_str())
            {
                link["face_name"] = Value::String(name.clone());
            }
        }
    }
    Ok(())
}
