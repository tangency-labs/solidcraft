//! A Surface Loft through sections on 3D sketch curves (a sketch's wires), with both ends `g0` and
//! no guide rails, runs through the sections' own curves exactly (#32055), as one with guide rails
//! already did. Older builds blended it through points sampled along each section, which rounded
//! the sections' corners and ran past them, in one face. This step marks every such saved surface
//! loft `sampled_sections`, so a design saved before keeps the surface it was saved with and what
//! refers to its faces and edges (a fillet, an extension, a face split) still finds them, as
//! #20545's `sampled_ends` does for sampled ends. A new surface loft has no mark, and a redefine
//! that does not say it drops it; an edit in the Surface Loft dialog keeps it, as it keeps what
//! else the dialog does not show. The last release opens a design with this change with a warning
//! about the newer format, builds every such open-section loft sampled, as it always did, and keeps
//! the field it cannot read when saving. A loft between closed 3D sketch sections (#32025) it
//! refuses, as it always did: only the exact loft builds those.
use solidcraft_geom::CollectBTree as _;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::DocError;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    if features.len() > crate::document::MAX_FEATURES {
        return Err(DocError::Invalid("document too large".into()));
    }
    // Each sketch feature's saved planar curves, by the feature's id: read once, so each
    // section curve is one lookup. A section curve that is not one of them is taken for a 3D
    // curve: a saved wire, or one a link refresh adds when the sketch is evaluated, which the
    // file does not hold. The mark only matters to a loft the evaluation finds through 3D
    // curves, so a curve taken for one wrongly (one deleted since) changes nothing.
    let mut planar: BTreeMap<u64, BTreeSet<&str>> = BTreeMap::new();
    for f in features.iter() {
        let Some(id) = f.get("id").and_then(Value::as_u64) else { continue };
        let Some(sketch) = f.get("sketch").filter(|s| s.is_object()) else { continue };
        let curves = sketch.get("curves").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let wires: BTreeSet<&str> = sketch
            .get("wires")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|w| w.get("id").and_then(Value::as_str))
            .collect_btree_set();
        // A wire's id is its own, whatever a planar curve is called.
        planar.entry(id).or_default().extend(curves.iter().filter_map(|c| c.get("id").and_then(Value::as_str)).filter(|c| !wires.contains(c)));
    }
    let mut marks = Vec::new();
    for (k, feature) in features.iter().enumerate() {
        if feature.get("type").and_then(Value::as_str) != Some("surface_loft") {
            continue;
        }
        let railed = feature.get("rails").and_then(Value::as_array).is_some_and(|r| !r.is_empty());
        let above_g0 = feature
            .get("continuity")
            .and_then(Value::as_array)
            .is_some_and(|ends| ends.iter().any(|g| g.as_str().is_some_and(|g| !g.eq_ignore_ascii_case("g0"))));
        let Some(sections) = feature.get("sections").and_then(Value::as_array) else { continue };
        // Only sketch sections: a body's edge chain kept the blend, and still does.
        let sketch_only = sections.iter().all(|s| s.get("body").is_none_or(Value::is_null));
        // A loft that says already how it is built (a design written with the field) keeps it.
        let said = feature.get("sampled_sections").is_some_and(|v| !v.is_null());
        if railed || above_g0 || !sketch_only || said {
            continue;
        }
        let in_space = sections.iter().any(|s| {
            let flat = s.get("sketch").and_then(Value::as_u64).and_then(|sketch| planar.get(&sketch));
            s.get("curves")
                .and_then(Value::as_array)
                .is_some_and(|c| c.iter().filter_map(Value::as_str).any(|c| !flat.is_some_and(|f| f.contains(c))))
        });
        if in_space {
            marks.push(k);
        }
    }
    for k in marks {
        if let Some(f) = features.get_mut(k).and_then(Value::as_object_mut) {
            f.insert("sampled_sections".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_surface_lofts_through_3d_sketch_curves_keep_their_sampled_sections() {
        let space = |id: u64| json!({"id": id, "type": "sketch", "sketch": {"curves": [{"id": "l1"}], "wires": [{"id": "w1"}, {"id": "w2"}]}});
        let flat = json!({"id": 3, "type": "sketch", "sketch": {"curves": [{"id": "l1"}]}});
        let sec = |sketch: u64, curve: &str| json!({"sketch": sketch, "curves": [curve]});
        let mut v = json!({"features": [
            space(1), space(2), flat,
            // 3D sketch sections, no rails, g0 (both ways of saving it): marked.
            {"id": 10, "type": "surface_loft", "sections": [sec(1, "w1"), sec(2, "w2")]},
            {"id": 11, "type": "surface_loft", "sections": [sec(1, "w1"), sec(3, "l1")], "continuity": ["g0", "G0"], "rails": []},
            // With rails it was always exact; above g0 it stays the blend; a body's edges stay
            // the blend; planar curves only (`l1` of a 3D sketch too) never took this route.
            {"id": 12, "type": "surface_loft", "sections": [sec(1, "w1"), sec(2, "w1")], "rails": [{"sketch": 1, "curves": ["w2"]}]},
            {"id": 13, "type": "surface_loft", "sections": [sec(1, "w1"), sec(2, "w1")], "continuity": ["g1", "g0"]},
            {"id": 14, "type": "surface_loft", "sections": [sec(1, "w1"), {"body": "Box", "edges": [[0, 0, 0]]}]},
            {"id": 15, "type": "surface_loft", "sections": [sec(3, "l1"), sec(1, "l1")]},
            {"id": 16, "type": "surface_loft", "sections": [{"sketch": 3, "profiles": [0]}, {"sketch": 3, "profiles": [0]}]},
            {"id": 17, "type": "loft", "sections": [sec(1, "w1"), sec(2, "w1")]},
            {"id": 18, "type": "surface_loft"}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<u64> =
            v["features"].as_array().unwrap().iter().filter(|f| f["sampled_sections"] == json!(true)).map(|f| f["id"].as_u64().unwrap()).collect();
        assert_eq!(marked, [10, 11]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once, "running the step again changes nothing");
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
        let too_many = vec![json!({"id": 1, "type": "box"}); crate::document::MAX_FEATURES + 1];
        assert!(super::step(&mut json!({"features": too_many})).is_err());
    }

    /// A section curve that is no saved planar curve of its sketch is taken for a 3D curve (a
    /// link refresh adds wires the file does not hold): a loft through one is marked too. A loft
    /// through saved planar curves only, or through profiles, is not.
    #[test]
    fn a_surface_loft_through_a_curve_a_link_refresh_adds_is_marked() {
        let linked = json!({"id": 1, "type": "sketch", "sketch": {"curves": [{"id": "l1"}], "links": [{"id": "k"}]}});
        let flat = json!({"id": 2, "type": "sketch", "sketch": {"curves": [{"id": "l1"}, {"id": "l2"}]}});
        let sec = |sketch: u64, curve: &str| json!({"sketch": sketch, "curves": [curve]});
        let mut v = json!({"features": [
            linked, flat,
            {"id": 10, "type": "surface_loft", "sections": [sec(1, "k.e3"), sec(2, "l1")]},
            {"id": 11, "type": "surface_loft", "sections": [sec(1, "l1"), sec(2, "l2")]},
            {"id": 12, "type": "surface_loft", "sections": [{"sketch": 2, "profiles": [0]}, {"sketch": 1, "profiles": [0]}]},
            {"id": 13, "type": "surface_loft", "sections": [sec(9, "x"), sec(2, "l1")]}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<u64> =
            v["features"].as_array().unwrap().iter().filter(|f| f["sampled_sections"] == json!(true)).map(|f| f["id"].as_u64().unwrap()).collect();
        assert_eq!(marked, [10, 13], "a refreshed curve, and a sketch the file does not hold");
    }

    /// A surface loft that already says `sampled_sections`, either way, keeps what it says; one
    /// without the field, or with null, is marked.
    #[test]
    fn a_surface_loft_that_says_sampled_sections_keeps_it() {
        let space = json!({"id": 1, "type": "sketch", "sketch": {"wires": [{"id": "w1"}, {"id": "w2"}]}});
        let loft = |id: u64, said: Option<serde_json::Value>| {
            let mut f = json!({"id": id, "type": "surface_loft", "sections": [{"sketch": 1, "curves": ["w1"]}, {"sketch": 1, "curves": ["w2"]}]});
            if let Some(v) = said {
                f["sampled_sections"] = v;
            }
            f
        };
        let mut v = json!({"features": [space, loft(10, None), loft(11, Some(json!(false))), loft(12, Some(json!(true))), loft(13, Some(serde_json::Value::Null))]});
        super::step(&mut v).unwrap();
        let said: Vec<serde_json::Value> = v["features"].as_array().unwrap().iter().skip(1).map(|f| f["sampled_sections"].clone()).collect();
        assert_eq!(said, [json!(true), json!(false), json!(true), json!(true)]);
    }
}
