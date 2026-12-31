//! An Intersect link to an axis now gives the point where the axis crosses the sketch plane, a line
//! only when the axis lies in the plane, and a refusal when it runs parallel to the plane off it
//! (#43863). Before, it projected the axis onto the sketch plane, as Project does, so an axis at a
//! slant gave a line along the sketch, and features could be built on that line (a revolve about
//! it). This step turns every saved Intersect link to an axis (an origin axis or a construction
//! axis) into a Project link, which gives exactly the line or point it gave before, so such designs
//! open as saved. Links made from now on keep the new rule. The last release warns about the newer
//! format number and opens the design; it reads the Project link as it reads any other.
use serde_json::Value;

pub const EACH_FEATURE: &[&str] = &["intersect"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for feature in features {
        let links = feature.get_mut("sketch").and_then(|s| s.get_mut("links")).and_then(Value::as_array_mut);
        for link in links.into_iter().flatten() {
            let Some(link) = link.as_object_mut() else { continue };
            let to_axis = matches!(
                link.get("source").and_then(|s| s.get("type")).and_then(Value::as_str),
                Some("axis" | "construction_axis")
            );
            if to_axis && link.get("kind").and_then(Value::as_str) == Some("intersect") {
                link.insert("kind".into(), Value::String("project".into()));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_intersect_links_to_an_axis_become_project_links() {
        let mut v = json!({"features": [
            {"type": "sketch", "sketch": {"links": [
                {"id": "j1", "kind": "intersect", "source": {"type": "construction_axis", "feature": 2}},
                {"id": "j2", "kind": "intersect", "source": {"type": "axis", "name": "X"}},
                {"id": "j3", "kind": "intersect", "source": {"type": "plane", "name": "XZ"}},
                {"id": "j4", "kind": "project", "source": {"type": "axis", "name": "Y"}},
                {"id": "j5", "source": {"type": "sketch_axis", "name": "x"}}
            ]}},
            {"type": "extrude"}
        ]});
        super::step(&mut v).unwrap();
        let links = &v["features"][0]["sketch"]["links"];
        assert_eq!(links[0]["kind"], "project");
        assert_eq!(links[1]["kind"], "project");
        assert_eq!(links[2]["kind"], "intersect");
        assert_eq!(links[3]["kind"], "project");
        assert_eq!(links[4].get("kind"), None);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
