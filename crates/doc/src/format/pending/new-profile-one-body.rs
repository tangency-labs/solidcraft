//! New extrude, revolve, sweep, and loft features honour the stored `touching: one_body`.
//! Older designs ignored that value for new bodies: clear it on opening so their bodies,
//! names, and references survive a rebuild. No additional field is saved. The last release
//! warns about the newer format and preserves fields it cannot read when saving.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        let profile = matches!(feature.get("type").and_then(Value::as_str), Some("extrude" | "revolve" | "sweep" | "loft"));
        let new_body = feature.get("operation").and_then(Value::as_str).is_none_or(|op| op == "new_body");
        if profile
            && new_body
            && feature.get("touching").and_then(Value::as_str) == Some("one_body")
            && let Some(object) = feature.as_object_mut()
        {
            object.remove("touching");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn new_profile_one_body_migration_preserves_old_new_bodies_only() {
        for kind in ["extrude", "revolve", "sweep", "loft"] {
            let mut value = json!({"features": [
                {"type": kind, "operation": "new_body", "touching": "one_body", "body_names": ["A", "A (2)"]},
                {"type": kind, "operation": "join", "touching": "one_body"},
                {"type": "combine", "operation": "new_body", "touching": "one_body"}
            ]});
            super::step(&mut value).unwrap();
            assert!(value["features"][0].get("touching").is_none());
            assert_eq!(value["features"][0]["body_names"], json!(["A", "A (2)"]));
            assert_eq!(value["features"][1]["touching"], "one_body");
            assert_eq!(value["features"][2]["touching"], "one_body");
        }
    }
}
