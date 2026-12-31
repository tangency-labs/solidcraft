//! A hole at the points of a sketch that an older design saved with Flip on gets
//! `legacy_inside_points` (#42629): it keeps choosing its side as it did, a point inside a body
//! choosing too. A point inside a body no longer chooses, so a point a hair under the face of a
//! leaning sketch no longer turns the holes away from the points on the face. Flip may have been
//! the way round that, and the side chosen now, flipped, would drill those holes into the air.
//! Holes saved without Flip, and every hole made now, take the side chosen now. An edit that keeps
//! the hole's sketch, points and Flip keeps the field. The last release opens a design with this
//! change with a warning about the newer format, chooses the side as it always did, and keeps the
//! field it cannot read when saving.
use serde_json::Value;

/// Each feature by itself; one it changes has this word (see `README.md`).
pub const EACH_FEATURE: &[&str] = &["flip"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        if feature.get("type").and_then(Value::as_str) != Some("hole") {
            continue;
        }
        if let Some(points) = feature.get_mut("points").and_then(Value::as_object_mut)
            && points.get("flip").and_then(Value::as_bool).unwrap_or(false)
            && !points.get("single").and_then(Value::as_bool).unwrap_or(false)
        {
            points.insert("legacy_inside_points".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    /// Only the holes at sketch points saved with Flip on get the field.
    #[test]
    fn older_flipped_holes_at_sketch_points_keep_their_side() {
        let mut v = json!({"features": [
            {"type": "hole", "points": {"sketch": 2, "ids": ["p1", "p2"], "flip": true}},
            {"type": "hole", "points": {"sketch": 2, "ids": ["p1", "p2"], "flip": false}},
            {"type": "hole", "points": {"sketch": 2, "ids": ["p1", "p2"]}},
            {"type": "hole", "points": {"sketch": 2, "ids": ["p1"], "flip": true, "single": true}},
            {"type": "hole", "position": [0, 0, 10], "direction": [0, 0, -1]},
            {"type": "extrude", "points": {"flip": true}}
        ]});
        super::step(&mut v).unwrap();
        let kept: Vec<_> = v["features"].as_array().unwrap().iter().map(|f| f["points"].get("legacy_inside_points").cloned()).collect();
        assert_eq!(kept, [Some(json!(true)), None, None, None, None, None]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once, "running the step again changes nothing");
    }

    /// A design this build saves names the change, so a hole made now with Flip on opens without the
    /// field. The same design as the last release saved it gets the field, and keeps it saved again.
    #[test]
    fn only_a_design_saved_before_the_change_gets_the_field() {
        let mut d = crate::Document::new("A");
        let mut sketch = solidcraft_sketch::Sketch::new();
        let point = sketch.add_point(cad_values::Vec2::new(5.0, 5.0), None).unwrap();
        let point = sketch.points[point].id.clone();
        let plane = crate::PlaneRef::Origin { name: "XY".into() };
        let sketch = d.add_feature(crate::FeatureKind::Sketch { plane, sketch }, Some("Points")).unwrap();
        let points = json!({"sketch": sketch, "ids": [point], "flip": true});
        let hole = json!({"type": "hole", "position": [5, 5, 0], "direction": [0, 0, -1], "diameter": "4", "points": points});
        d.add_feature(serde_json::from_value(hole).unwrap(), Some("Holes")).unwrap();
        let kept = |d: &crate::Document| {
            d.features.iter().find_map(|f| match &f.kind {
                crate::FeatureKind::Hole { points: Some(p), .. } => Some(p.legacy_inside_points),
                _ => None,
            })
        };
        assert_eq!(kept(&crate::format::read(&d.to_json()).unwrap()), Some(false));
        let mut older: Value = serde_json::from_str(&d.to_json()).unwrap();
        older["format"] = Value::from(format!("solidcraft/{}", crate::format::FORMAT - 1));
        older.as_object_mut().unwrap().remove("format_pending");
        let opened = crate::format::read(&older.to_string()).unwrap();
        assert_eq!(kept(&opened), Some(true));
        assert_eq!(kept(&crate::format::read(&opened.to_json()).unwrap()), Some(true));
    }
}
