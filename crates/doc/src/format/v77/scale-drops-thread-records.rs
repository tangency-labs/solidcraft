//! A Scale feature drops the thread records of the bodies it scales and warns, since a scaled
//! body no longer carries the recorded standard diameter, pitch or axis. A Scale saves
//! `"keeps_thread_records": true` when it is to keep them. A design saved before this change
//! has no such value, so this step marks every Scale in it: its scaled bodies keep their thread
//! records as they did when it was saved. A Scale made after the change has no mark and drops
//! them. The last release opens a design saved with this change with a warning about the newer
//! format and keeps its scaled bodies' thread records, and saving keeps the file's format number
//! (`crates/doc/src/newer_file.rs`).
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(features) = v.get_mut("features").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    for feature in features {
        if feature.get("type").and_then(Value::as_str) == Some("scale")
            && let Some(kind) = feature.as_object_mut()
        {
            kind.insert("keeps_thread_records".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_scales_keep_their_thread_records() {
        let mut v = json!({"features": [
            {"type": "scale", "bodies": ["Pin"], "factor": "2"},
            {"type": "extrude", "distance": "5"}
        ]});
        super::step(&mut v).unwrap();
        assert_eq!(v["features"][0]["keeps_thread_records"], json!(true));
        assert!(v["features"][1].get("keeps_thread_records").is_none());
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
