//! An Extrude, Revolve, Surface Extrude or Surface Revolve drawn on another component's sketch
//! saves `Feature::profile_frame` since format 64: where its component stood beside the sketch's.
//! A move or a joint of the component then moves the body whole. A design saved before has no such
//! frame. Its body stayed on the sketch when its component moved, while an end picked by a point,
//! and the picks of later features, moved with the component: the body changed its size and lost
//! faces (#12040).
//!
//! `Feature::profile_places` is new beside it: where the component stood in each component that holds
//! it, for one nested deeper than the component that also holds the sketch's. An end picked on a part
//! of the same assembly is read from there. A design that has the frame alone reads such an end where
//! both parts stand now, as it did.
//!
//! This step gives those features the frame they stand in as saved, and the places. The design opens with the same
//! bodies, and later moves carry them. A design that captured positions in its timeline, or moved
//! bodies between components, is left as it is: a feature there may have been built from another
//! place than the saved one. The last release reads the frames as its own designs' and warns about
//! the newer format number.
//!
//! Only placements and a few fields of each feature are read, so a design of any size opens.
use crate::{Mat, Occurrence, PickedPlacement};
use serde_json::value::RawValue;
use std::collections::HashMap;

/// A body can only be drawn on another component's sketch where components are placed.
pub const TEXT_WORDS: &[&str] = &["\"occurrences\""];

/// The features built from a sketch as a profile alone.
const DRAWN: [&str; 4] = ["extrude", "revolve", "surface_extrude", "surface_revolve"];

/// The features after which a design's saved placements may not be those a feature was built in.
const REPLACED: [&str; 2] = ["capture_position", "body_transfer"];

#[derive(serde::Deserialize)]
struct Design<'a> {
    #[serde(default)]
    components: Vec<crate::Component>,
    #[serde(default)]
    occurrences: Vec<Occurrence>,
    #[serde(borrow)]
    features: Vec<&'a RawValue>,
}

/// What the step reads of a feature.
#[derive(serde::Deserialize)]
struct Facts<'a> {
    id: u64,
    #[serde(default)]
    component: u64,
    #[serde(rename = "type", borrow)]
    kind: std::borrow::Cow<'a, str>,
    /// A sketch's own drawing, or the id of the sketch a feature is drawn on.
    #[serde(borrow)]
    sketch: Option<&'a RawValue>,
    /// Whether the feature has its frame, whatever it says.
    #[serde(default, rename = "profile_frame", deserialize_with = "present")]
    framed: bool,
}

/// `true` for a field that is there, its value unread.
fn present<'de, D: serde::Deserializer<'de>>(value: D) -> Result<bool, D::Error> {
    <serde::de::IgnoredAny as serde::Deserialize>::deserialize(value).map(|_| true)
}

/// The components `component` is placed in, itself first, each with its placement in the next.
fn placed_in(first: &HashMap<u64, &Occurrence>, mut component: u64) -> Vec<(u64, Mat)> {
    let mut chain = Vec::new();
    while chain.len() < crate::MAX_PLACEMENT_DEPTH
        && let Some(o) = first.get(&component)
    {
        chain.push((component, o.transform));
        component = o.parent;
    }
    chain.push((component, crate::IDENTITY));
    chain
}

/// Where `component` stands in each component that holds it, up to the nearest one that holds
/// `owner` too. `None` when it holds `owner` itself, or stands there mirrored.
fn beside(first: &HashMap<u64, &Occurrence>, component: u64, owner: u64) -> Option<Vec<PickedPlacement>> {
    let above = placed_in(first, owner);
    let mut m = crate::IDENTITY;
    let mut places = Vec::new();
    for (at, transform) in placed_in(first, component) {
        if at != component {
            places.push(PickedPlacement { component: at, placement: m });
        }
        if above.iter().any(|(c, _)| *c == at) {
            return (at != component && places.iter().all(|p| crate::is_placement(&p.placement))).then_some(places);
        }
        m = crate::mat_mul(&transform, &m);
    }
    None
}

pub fn text_step(text: &str, _applied: Option<&[String]>) -> crate::Result<Option<String>> {
    // What can't be read here is for the design's reader to refuse, in its own words.
    let Ok(design) = serde_json::from_str::<Design>(text) else { return Ok(None) };
    let facts: Vec<Option<Facts>> = design.features.iter().map(|f| serde_json::from_str(f.get()).ok()).collect();
    if facts.iter().flatten().any(|f| REPLACED.contains(&f.kind.as_ref())) {
        return Ok(None);
    }
    let mut context = crate::Document::new("profile frames");
    context.next_id = design.occurrences.iter().map(|o| o.id).max().unwrap_or(0).saturating_add(1);
    context.components = design.components.into();
    context.components.retain(|c| c.id != 0);
    context.occurrences = design.occurrences;
    if context.place_unplaced_components().is_err() {
        return Ok(None);
    }
    let mut first = HashMap::with_capacity(context.occurrences.len());
    for o in &context.occurrences {
        first.entry(o.component).or_insert(o);
    }
    let owners: HashMap<u64, u64> = facts.iter().flatten().filter(|f| f.kind == "sketch").map(|f| (f.id, f.component)).collect();
    let mut out = String::new();
    let mut copied = 0;
    for (part, facts) in design.features.iter().zip(&facts) {
        let Some(f) = facts else { continue };
        if !DRAWN.contains(&f.kind.as_ref()) || f.framed {
            continue;
        }
        let sketch = f.sketch.and_then(|s| serde_json::from_str::<u64>(s.get()).ok());
        let Some(owner) = sketch.and_then(|id| owners.get(&id)).filter(|owner| **owner != f.component) else { continue };
        let Some(places) = beside(&first, f.component, *owner) else { continue };
        let Some(frame) = places.last().map(|p| p.placement) else { continue };
        // The feature is a slice of the text: its first field starts after its bracket.
        let start = (part.get().as_ptr() as usize).saturating_sub(text.as_ptr() as usize).saturating_add(1);
        let (Some(before), Ok(frame)) = (text.get(copied..start).filter(|t| t.ends_with('{')), serde_json::to_string(&frame)) else { continue };
        out.extend([before, "\"profile_frame\":", frame.as_str(), ","]);
        if places.len() > 1
            && f.kind != "surface_revolve"
            && let Ok(places) = serde_json::to_string(&places)
        {
            out.extend(["\"profile_places\":", places.as_str(), ","]);
        }
        copied = start;
    }
    if copied == 0 {
        return Ok(None);
    }
    out.push_str(text.get(copied..).unwrap_or_default());
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    fn at(x: f64, y: f64, z: f64) -> crate::Mat {
        [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, y, z, 1.0]]
    }

    /// Skeleton 1 and Assembly 2 in the root, Part 3 in Assembly 2.
    fn design(features: Value) -> Value {
        json!({
            "components": [
                {"id": 1, "name": "Skeleton", "parent": 0},
                {"id": 2, "name": "Assembly", "parent": 0},
                {"id": 3, "name": "Part", "parent": 2},
            ],
            "occurrences": [
                {"id": 10, "component": 1, "parent": 0, "name": "Skeleton:1", "transform": at(100.0, 0.0, 0.0)},
                {"id": 11, "component": 2, "parent": 0, "name": "Assembly:1", "transform": at(20.0, 0.0, 0.0)},
                {"id": 12, "component": 3, "parent": 2, "name": "Part:1", "transform": at(0.0, 3.0, 0.0)},
            ],
            "features": features,
        })
    }

    fn stepped(v: &Value) -> Option<Value> {
        super::text_step(&v.to_string(), None).unwrap().map(|text| serde_json::from_str(&text).unwrap())
    }

    #[test]
    fn a_body_drawn_on_another_components_sketch_gets_the_frame_it_stands_in() {
        let v = design(json!([
            {"id": 4, "type": "sketch", "component": 1, "sketch": {}},
            {"id": 5, "type": "sketch", "component": 2, "sketch": {}},
            {"id": 6, "type": "extrude", "component": 3, "sketch": 4},
            {"id": 7, "type": "revolve", "name": "profile_frame", "component": 3, "sketch": 5},
            {"id": 8, "type": "extrude", "component": 2, "sketch": 5},
            {"id": 9, "type": "extrude", "component": 0, "sketch": 4},
            {"id": 13, "type": "surface_extrude", "component": 2, "sketch": 4, "profile_frame": at(1.0, 2.0, 3.0)},
            {"id": 14, "type": "shell", "component": 3},
        ]));
        let mut expected = v.clone();
        expected["features"][2]["profile_frame"] = json!(at(20.0, 3.0, 0.0));
        expected["features"][2]["profile_places"] =
            json!([{"component": 2, "placement": at(0.0, 3.0, 0.0)}, {"component": 0, "placement": at(20.0, 3.0, 0.0)}]);
        // The Assembly holds both the sketch and the Part.
        expected["features"][3]["profile_frame"] = json!(at(0.0, 3.0, 0.0));
        assert_eq!(stepped(&v), Some(expected.clone()));
        assert_eq!(stepped(&expected), None, "a design with its frames is left alone");
    }

    #[test]
    fn designs_whose_placements_may_have_changed_since_are_left_alone() {
        for kind in super::REPLACED {
            let v = design(json!([
                {"id": 4, "type": "sketch", "component": 1, "sketch": {}},
                {"id": 6, "type": "extrude", "component": 3, "sketch": 4},
                {"id": 7, "type": kind},
            ]));
            assert_eq!(stepped(&v), None, "{kind}");
        }
        for text in ["", "[]", "{}", r#"{"features":[1,null,{"id":"x"}],"occurrences":[]}"#, r#"{"features":{}}"#] {
            assert_eq!(super::text_step(text, None).unwrap(), None, "{text}");
        }
    }

    #[test]
    fn components_placed_in_each_other_end() {
        let mut v = design(json!([
            {"id": 4, "type": "sketch", "component": 1, "sketch": {}},
            {"id": 6, "type": "extrude", "component": 3, "sketch": 4},
        ]));
        v["occurrences"][1]["parent"] = json!(3);
        assert_eq!(stepped(&v), None);
    }
}
