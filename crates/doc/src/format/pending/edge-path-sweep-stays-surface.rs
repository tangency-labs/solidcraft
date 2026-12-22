//! A Surface Sweep along a body's edges (`path_body`) follows its `stays_surface` (#36288): a
//! result whose shells close is a closed surface body, as along a sketch's curves. Until now such
//! a sweep saved `"stays_surface": true` and made a solid of a closed result all the same, so an
//! older design's loses the field: it says what the design built, and the joins, cuts and
//! measurements after it keep their result. The last release opens a design that has the field
//! with a warning about the newer format number, and makes those closed results solids.

use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for f in features.iter_mut().filter_map(Value::as_object_mut) {
        if f.get("type").and_then(Value::as_str) == Some("surface_sweep") && f.get("path_body").is_some_and(|b| !b.is_null()) {
            f.remove("stays_surface");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// Only a Surface Sweep along a body's edges loses the field it never followed.
    #[test]
    fn only_an_older_designs_sweeps_along_edges_lose_the_setting() {
        let mut v = json!({"features": [
            {"type": "surface_sweep", "path_body": "Cyl", "stays_surface": true},
            {"type": "surface_sweep", "path_body": null, "stays_surface": true},
            {"type": "surface_sweep", "path_sketch": 2, "stays_surface": true},
            {"type": "surface_loft", "stays_surface": true},
            {"type": "sweep", "path_body": "Cyl"}
        ]});
        super::step(&mut v).unwrap();
        let kept: Vec<bool> = v["features"].as_array().unwrap().iter().map(|f| f.get("stays_surface") == Some(&json!(true))).collect();
        assert_eq!(kept, [false, true, true, true, false]);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
