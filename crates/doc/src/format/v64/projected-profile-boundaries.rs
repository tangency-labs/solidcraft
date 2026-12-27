//! Whole-body projections saved as traced lines and circular arcs keep their complete
//! single-loop profile identity in the link's `profile_boundary` (the original curve IDs).
//! The step records it before rebuild replaces the trace with exact projected curves. A
//! downstream curve pick then requires the same source's uniquely certified complete loop;
//! partial, split or ambiguous boundaries retain the existing profile error. New projections
//! omit the field and keep their current curve-pick semantics. Older designs without a complete
//! single-loop projection are unchanged. The last release asks for an update instead of meeting
//! a format it cannot read: it warns about the newer format number, opens what it can read and
//! keeps unknown fields untouched when saving (`crates/doc/src/newer_file.rs`).
use serde_json::Value;
use solidcraft_sketch::{CurveKind, LinkKind, LinkSource, Sketch};

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(features) = v.get_mut("features").and_then(Value::as_array_mut) else { return Ok(()) };
    for feature in features {
        if feature.get("type").and_then(Value::as_str) != Some("sketch") {
            continue;
        }
        // Keep migration work bounded even before the typed document has been validated.
        if feature
            .get("sketch")
            .and_then(|raw| raw.get("curves"))
            .and_then(Value::as_array)
            .is_none_or(|curves| curves.len() > solidcraft_sketch::MAX_LINK_ENTITIES)
        {
            continue;
        }
        // Only a sketch with a projection of a body is of interest: leave the rest alone, unjudged.
        let projects_a_body = feature
            .pointer("/sketch/links")
            .and_then(Value::as_array)
            .is_some_and(|links| links.iter().any(|link| link.pointer("/source/type").and_then(Value::as_str) == Some("body")));
        if !projects_a_body {
            continue;
        }
        // The design is only validated once upgraded: judge this sketch by the same validator first.
        if crate::format::validate_design_value(&serde_json::json!({"features": [&*feature]})).is_err() {
            continue;
        }
        let Some(raw) = feature.get_mut("sketch") else { continue };
        let Ok(text) = serde_json::to_string(raw) else { continue };
        let Ok(sketch) = crate::json_budget::from_str_bounded_typed::<Sketch>(&text, crate::json_budget::MAX_VALUE_MEMORY_BYTES) else { continue };
        // A whole number past the range reaches a point as written: refuse it before profiles are found.
        if sketch.validate_point_positions().is_err() {
            continue;
        }
        if sketch.links.len().saturating_mul(sketch.curves.len()) > 4_000_000 {
            continue;
        }
        if !sketch.links.iter().any(|link| {
            !link.lost && link.profile_boundary.is_empty() && link.kind == LinkKind::Project && matches!(link.source, LinkSource::Body { .. })
        }) {
            continue;
        }
        let search = solidcraft_sketch::find_profiles_checked(&sketch);
        if search.incomplete {
            continue;
        }
        let Some(links) = raw.get_mut("links").and_then(Value::as_array_mut) else { continue };
        for (link, written) in sketch.links.iter().zip(links) {
            if link.lost || !link.profile_boundary.is_empty() || link.kind != LinkKind::Project || !matches!(link.source, LinkSource::Body { .. }) {
                continue;
            }
            let output: Vec<_> = sketch.curves.iter().filter(|curve| curve.link.as_deref() == Some(link.id.as_str())).collect();
            if output.is_empty()
                || output.iter().any(|curve| !matches!(curve.kind, CurveKind::Line { .. } | CurveKind::Arc { .. } | CurveKind::Circle { .. }))
            {
                continue;
            }
            let mut ids: Vec<_> = output.iter().map(|curve| curve.id.clone()).collect();
            ids.sort();
            if ids.windows(2).any(|pair| pair[0] == pair[1]) {
                continue;
            }
            let matches = search
                .profiles
                .iter()
                .filter(|profile| profile.whole_curve_boundaries().is_some_and(|(outer, holes)| holes.is_empty() && outer == ids));
            if matches.count() == 1
                && let Some(written) = written.as_object_mut()
            {
                written.insert("profile_boundary".into(), Value::Array(ids.into_iter().map(Value::String).collect()));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use serde_json::{Value, json};

    /// A square traced from a body's silhouette: four lines, the projection `j1`'s output.
    fn traced_square() -> Value {
        let line = |id: &str, a: u32, b: u32| json!({"a": a, "b": b, "construction": false, "id": id, "link": "j1", "type": "line"});
        json!({"id": 3, "name": "Sketch2", "type": "sketch", "suppressed": false,
            "plane": {"type": "named", "name": "XY"},
            "sketch": {"constraints": [], "counters": {"j": 1, "l": 5, "p": 4},
                "curves": [line("l1", 1, 2), line("l2", 2, 3), line("l3", 3, 4), line("l4", 4, 1)],
                "links": [{"id": "j1", "kind": "project", "source": {"type": "body", "body": "Body1"}}],
                "points": [
                    {"fixed": true, "id": "origin", "pos": [0.0, 0.0]},
                    {"fixed": true, "id": "p1", "link": "j1", "pos": [-10.0, -10.0]},
                    {"fixed": true, "id": "p2", "link": "j1", "pos": [10.0, -10.0]},
                    {"fixed": true, "id": "p3", "link": "j1", "pos": [10.0, 10.0]},
                    {"fixed": true, "id": "p4", "link": "j1", "pos": [-10.0, 10.0]}]}})
    }

    #[test]
    fn a_traced_silhouette_records_its_outline() {
        let mut v = json!({"features": [traced_square()]});
        super::step(&mut v).unwrap();
        assert_eq!(v["features"][0]["sketch"]["links"][0]["profile_boundary"], json!(["l1", "l2", "l3", "l4"]));
    }

    /// The sketch is judged before the design is validated, and a point written as a whole number
    /// past the range (`18446744073709551615`) passes that check: finding its profiles overflowed.
    #[test]
    fn a_traced_sketch_with_a_point_past_the_range_is_left_alone() {
        for far in [json!(18446744073709551615u64), json!(-9223372036854775808i64), json!(10000000000u64)] {
            let mut sketch = traced_square();
            sketch["sketch"]["points"][1]["pos"][0] = far.clone();
            let mut v = json!({"features": [sketch]});
            let before = v.clone();
            super::step(&mut v).unwrap();
            assert_eq!(v, before, "{far}");
        }
    }
}
