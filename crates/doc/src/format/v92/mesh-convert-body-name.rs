//! Convert Mesh gives its solid the name in the feature's own `body_names`, which Rename Body
//! stores (#31973). Releases up to 0.64.0 ignored that name and always named the solid after the
//! mesh (`body`), and later features refer to it so. This step drops a stored name that differs
//! from the mesh's, and the requested names, so an older design keeps the name it showed. The
//! last release warns about the newer format, opens the design and names the solid after the mesh.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        if feature.get("type").and_then(Value::as_str) != Some("mesh_convert") {
            continue;
        }
        let stale = feature.pointer("/body_names/0").is_some_and(|stored| Some(stored) != feature.get("body"));
        if let Some(feature) = feature.as_object_mut() {
            if stale {
                feature.remove("body_names");
            }
            feature.remove("requested_body_names");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn an_older_converted_mesh_keeps_the_meshs_name() {
        let mut v = json!({"features": [
            {"type": "mesh_convert", "body": "cube", "body_names": ["cube"], "requested_body_names": ["block"]},
            {"type": "mesh_convert", "body": "block", "body_names": ["cube"]},
            {"type": "mesh_convert", "body": "cube"},
            {"type": "box", "body_names": ["A"], "requested_body_names": ["B"]}
        ]});
        super::step(&mut v).unwrap();
        let expected = json!({"features": [
            {"type": "mesh_convert", "body": "cube", "body_names": ["cube"]},
            {"type": "mesh_convert", "body": "block"},
            {"type": "mesh_convert", "body": "cube"},
            {"type": "box", "body_names": ["A"], "requested_body_names": ["B"]}
        ]});
        assert_eq!(v, expected);
        super::step(&mut v).unwrap();
        assert_eq!(v, expected);
    }
}
