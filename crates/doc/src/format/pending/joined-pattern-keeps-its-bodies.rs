//! A Pattern with Join of several bodies leaves pieces. One that holds a picked body keeps that body's
//! name now, and with it its material (#41807); older builds named every piece but the first after the first
//! body (`Rail (2)` for the piece with `Bar`). The later features of a saved design name the pieces so,
//! and so may its materials and looks. This step marks every saved Pattern with Join of several bodies
//! `join_named_after_first`, which names its pieces as before. The mark stays when the Pattern is edited. The last
//! release warns about the newer format number and names every piece after the first body, also those of a
//! Pattern made since: what names a kept body after it there reports that the body is unknown.
use serde_json::Value;

/// Each feature is marked by itself, so a large design is upgraded without holding it whole.
pub const EACH_FEATURE: &[&str] = &["pattern"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_object_mut) {
        let joins_several = feature.get("type").and_then(Value::as_str) == Some("pattern")
            && feature.get("join") == Some(&Value::Bool(true))
            && feature.get("bodies").and_then(Value::as_array).is_some_and(|bodies| bodies.len() > 1);
        if joins_several {
            feature.insert("join_named_after_first".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_joined_patterns_of_several_bodies_are_marked() {
        let mut v = json!({"features": [
            {"type": "pattern", "bodies": ["Rail", "Bar"], "join": true, "features": []},
            {"type": "pattern", "bodies": ["Rail", "Bar"], "features": []},
            {"type": "pattern", "bodies": ["Rail"], "join": true, "features": []},
            {"type": "pattern", "features": [1, 2], "join": true},
            {"type": "mirror", "bodies": ["Rail", "Bar"], "combine": true}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<bool> = v["features"].as_array().unwrap().iter().map(|f| f["join_named_after_first"] == json!(true)).collect();
        assert_eq!(marked, [true, false, false, false, false]);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
