//! A face extrude's profile is saved as the face it was made from (`"type": "linked_faces"`, the
//! links of its sketch that project the face's edges): every profile inside the face, found again
//! from the face on every evaluation. Before, it was saved as the curve ids of the face's outline
//! as projected then, and a change that gave the face more or fewer edges (a hole's circle
//! growing across the face's edge) rebuilt the projection with new ids: the extrude then failed
//! ("no profile of Sketch4 is bounded by exactly the curves …") or took a guessed profile with a
//! warning.
//!
//! This step rewrites an older extrude whose sketch holds nothing but one automatic face
//! projection (a face extrude, or a sketch on a face with nothing drawn) and whose single saved
//! loop is exactly that projection's whole outline, as its sketch was last solved: there the old
//! pick and the whole face are the same profile, so the design builds as it did, and now also
//! after such a change. Any other extrude is left as it is. The last release opens a design with
//! this change with a warning about the newer format: it can't read a `linked_faces` pick, so it
//! keeps such an extrude on the timeline unbuilt and saves it back as it came
//! (`crates/doc/src/newer_file.rs`).
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use solidcraft_sketch::{LinkKind, LinkSource, Sketch};

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(features) = v.get_mut("features").and_then(Value::as_array_mut) else { return Ok(()) };
    // The automatic face projection each face-only sketch is made of, and its curve ids.
    let mut faces: BTreeMap<u64, (String, BTreeSet<String>)> = BTreeMap::new();
    for feature in features.iter() {
        if feature.get("type").and_then(Value::as_str) != Some("sketch") {
            continue;
        }
        let (Some(id), Some(raw)) = (feature.get("id").and_then(Value::as_u64), feature.get("sketch")) else { continue };
        // Only a bounded sketch holding an automatic face projection is of interest: leave the rest
        // alone, unjudged.
        let bounded = raw.get("curves").and_then(Value::as_array).is_some_and(|curves| curves.len() <= solidcraft_sketch::MAX_LINK_ENTITIES);
        let projects_a_face = raw
            .get("links")
            .and_then(Value::as_array)
            .is_some_and(|links| links.iter().any(|link| link.get("auto_face").and_then(Value::as_bool) == Some(true)));
        if !bounded || !projects_a_face {
            continue;
        }
        // The design is only validated once upgraded: judge this sketch by the same validator first.
        if crate::format::validate_design_value(&json!({"features": [feature]})).is_err() {
            continue;
        }
        if let Some(face) = face_only_sketch(raw) {
            faces.insert(id, face);
        }
    }
    if faces.is_empty() {
        return Ok(());
    }
    for feature in features.iter_mut() {
        if feature.get("type").and_then(Value::as_str) != Some("extrude") || feature.get("thin").is_some_and(|thin| !thin.is_null()) {
            continue;
        }
        let Some((link, curves)) = feature.get("sketch").and_then(Value::as_u64).and_then(|sketch| faces.get(&sketch)) else { continue };
        let Some(profiles) = feature.get("profiles") else { continue };
        if profiles.get("type").and_then(Value::as_str) != Some("curves") {
            continue;
        }
        let Some([saved]) = profiles.get("loops").and_then(Value::as_array).map(Vec::as_slice) else { continue };
        let Some(saved) = saved.as_array() else { continue };
        let ids: Vec<&str> = saved.iter().filter_map(Value::as_str).collect();
        let unique: BTreeSet<&str> = ids.iter().copied().collect();
        if ids.len() != saved.len() || unique.len() != ids.len() || unique != curves.iter().map(String::as_str).collect() {
            continue;
        }
        if let Some(o) = feature.as_object_mut() {
            o.insert("profiles".into(), json!({"type": "linked_faces", "links": [link]}));
        }
    }
    Ok(())
}

/// The automatic face projection `raw` (a sketch as saved) consists of, with its curve ids, when
/// every curve of the sketch is that projection's, its outline is one complete profile without
/// holes, and nothing else bounds a profile.
fn face_only_sketch(raw: &Value) -> Option<(String, BTreeSet<String>)> {
    // Keep migration work bounded even before the typed document has been validated.
    if raw.get("curves").and_then(Value::as_array).is_none_or(|curves| curves.len() > solidcraft_sketch::MAX_LINK_ENTITIES) {
        return None;
    }
    let mut sketch: Sketch = serde_json::from_value(raw.clone()).ok()?;
    // Weighted splines drawn in chords, as they were when this step was written: a later step
    // marks the design's own (`rational-profile-pieces.rs`).
    for curve in &mut sketch.curves {
        curve.chords = true;
    }
    // A whole number past the range reaches a point as written: refuse it before profiles are found.
    sketch.validate_point_positions().ok()?;
    let mut links = sketch.links.iter().filter(|link| link.auto_face);
    let link = links.next()?;
    if links.next().is_some() || link.lost || link.frozen || link.kind != LinkKind::Project || !matches!(link.source, LinkSource::Face { .. }) {
        return None;
    }
    if sketch.curves.is_empty() || sketch.curves.iter().any(|curve| curve.link.as_deref() != Some(link.id.as_str()) || curve.construction) {
        return None;
    }
    let ids: BTreeSet<String> = sketch.curves.iter().map(|curve| curve.id.clone()).collect();
    if ids.len() != sketch.curves.len() {
        return None;
    }
    let search = solidcraft_sketch::find_profiles_checked(&sketch);
    let [profile] = search.profiles.as_slice() else { return None };
    let (outer, holes) = profile.whole_curve_boundaries()?;
    (!search.incomplete && holes.is_empty() && outer.iter().cloned().collect::<BTreeSet<_>>() == ids).then(|| (link.id.clone(), ids))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use serde_json::{Value, json};

    /// A sketch on a 20 mm square's bottom face, as a face extrude saves it: the face's four edges
    /// projected automatically, and nothing else.
    fn face_sketch(extra: Option<Value>) -> Value {
        let mut curves = vec![
            json!({"a": 1, "b": 2, "construction": false, "id": "l1", "link": "j1", "type": "line"}),
            json!({"a": 2, "b": 3, "construction": false, "id": "l2", "link": "j1", "type": "line"}),
            json!({"a": 3, "b": 4, "construction": false, "id": "l3", "link": "j1", "type": "line"}),
            json!({"a": 4, "b": 1, "construction": false, "id": "l4", "link": "j1", "type": "line"}),
        ];
        curves.extend(extra);
        json!({"id": 3, "name": "Sketch2", "type": "sketch", "suppressed": false,
            "plane": {"type": "named", "name": "XY"},
            "sketch": {"constraints": [], "counters": {"j": 1, "l": 5, "p": 4}, "curves": curves,
                "links": [{"auto_face": true, "face_name": "F2:start", "id": "j1", "kind": "project",
                    "source": {"at": [0.0, 0.0, 0.0], "body": "Body1", "type": "face"}}],
                "points": [
                    {"fixed": true, "id": "origin", "pos": [0.0, 0.0]},
                    {"fixed": true, "id": "p1", "link": "j1", "pos": [-10.0, -10.0]},
                    {"fixed": true, "id": "p2", "link": "j1", "pos": [10.0, -10.0]},
                    {"fixed": true, "id": "p3", "link": "j1", "pos": [10.0, 10.0]},
                    {"fixed": true, "id": "p4", "link": "j1", "pos": [-10.0, 10.0]}]}})
    }

    fn extrude(loops: Value) -> Value {
        json!({"id": 4, "name": "Extrude2", "type": "extrude", "sketch": 3, "operation": "join", "targets": ["Body1"],
            "extent": {"distance": "5"}, "profiles": {"type": "curves", "loops": loops}})
    }

    #[test]
    fn a_face_extrude_saved_by_its_outline_curves_becomes_the_whole_face() {
        let mut v = json!({"features": [face_sketch(None), extrude(json!([["l4", "l2", "l1", "l3"]]))]});
        super::step(&mut v).unwrap();
        assert_eq!(v["features"][1]["profiles"], json!({"type": "linked_faces", "links": ["j1"]}));
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
    }

    /// The sketch is judged before the design is validated, and a point written as a whole number
    /// past the range (`18446744073709551615`) passes that check: finding its profiles overflowed.
    #[test]
    fn a_face_sketch_with_a_point_past_the_range_is_left_alone() {
        for far in [json!(18446744073709551615u64), json!(-9223372036854775808i64), json!(10000000000u64)] {
            let mut sketch = face_sketch(None);
            sketch["sketch"]["points"][1]["pos"][0] = far.clone();
            let mut v = json!({"features": [sketch, extrude(json!([["l4", "l2", "l1", "l3"]]))]});
            let before = v.clone();
            super::step(&mut v).unwrap();
            assert_eq!(v, before, "{far}");
        }
    }

    /// A weighted cubic has exact pieces now, but had none when this step was released: an outline
    /// with one was no whole-curve profile, and its extrude keeps its pick of curve ids. With its
    /// weights equal it had them, and the same outline becomes the whole face. (The left edge as a
    /// cubic from (-10, 10) to (-10, -10) bulging out through (-15, 5) and (-15, -5).)
    #[test]
    fn a_face_with_a_weighted_cubic_edge_keeps_its_picked_curves() {
        for (weights, whole) in [([1.0, 2.0, 2.5, 1.0], false), ([1.0, 1.0, 1.0, 1.0], true)] {
            let mut sketch = face_sketch(None);
            let points = sketch["sketch"]["points"].as_array_mut().unwrap();
            points.push(json!({"fixed": true, "id": "p5", "link": "j1", "pos": [-15.0, 5.0]}));
            points.push(json!({"fixed": true, "id": "p6", "link": "j1", "pos": [-15.0, -5.0]}));
            sketch["sketch"]["curves"][3] = json!({"construction": false, "id": "l4", "link": "j1", "type": "spline", "control": true,
                "degree": 3, "pts": [4, 5, 6, 1], "nurbs": {"knots": [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], "weights": weights}});
            let mut v = json!({"features": [sketch, extrude(json!([["l1", "l2", "l3", "l4"]]))]});
            super::step(&mut v).unwrap();
            let want = if whole { "linked_faces" } else { "curves" };
            assert_eq!(v["features"][1]["profiles"]["type"], want, "{weights:?}");
        }
    }

    #[test]
    fn extrudes_that_are_not_the_whole_face_alone_stay_as_they_are() {
        // Part of the outline, a curve listed twice, two loops: not the face's whole outline.
        for loops in [json!([["l1", "l2", "l3"]]), json!([["l1", "l2", "l3", "l4", "l4"]]), json!([["l1", "l2", "l3", "l4"], ["l1"]])] {
            let mut v = json!({"features": [face_sketch(None), extrude(loops.clone())]});
            let before = v.clone();
            super::step(&mut v).unwrap();
            assert_eq!(v, before, "{loops}");
        }
        // A curve drawn in the sketch: the pick named the curves it was picked by.
        let drawn = json!({"a": 1, "b": 3, "construction": false, "id": "l5", "type": "line"});
        let mut v = json!({"features": [face_sketch(Some(drawn)), extrude(json!([["l1", "l2", "l3", "l4"]]))]});
        let before = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, before);
        // A sketch whose projection is not automatic (Project picked by hand).
        let mut sketch = face_sketch(None);
        sketch["sketch"]["links"][0]["auto_face"] = json!(false);
        let mut v = json!({"features": [sketch, extrude(json!([["l1", "l2", "l3", "l4"]]))]});
        let before = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, before);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
