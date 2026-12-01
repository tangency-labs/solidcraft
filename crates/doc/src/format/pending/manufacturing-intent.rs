//! A design can keep its manufacturing intent (`"manufacturing_intent": {"setups"?: [{"id", "name",
//! "process": "fdm" | "cnc" | "none", "target"?: {"type": "body", "body"}, "profile"?:
//! {"direction"?: [x, y, z], "layer_height"?, "line_width"?, "min_wall"?}}], "active_setup"?: id,
//! "items"?: [{"id", "kind", "target": {"body", "faces": [names]}, "state": "on" | "off",
//! "visible"?: false, "values"?: {process: {"type", "value"}}}]}, #21070, RFC 0023): the ways
//! the design is made (setups, each a process, what it covers and the process's profile: for FDM
//! the print direction, default +Z, the layer height, default 0.2 mm, the nozzle's line width,
//! default 0.45 mm, and the thinnest wall, default 0.8 mm; none by default), the one that is
//! active, and the things the user switched on or off or gave a value, each of a named kind
//! (`print_bridge` first) and held by the exact names of its faces. The bodies and features never
//! change; an export from a setup adds that setup's intent to its own copy. The field is saved
//! only when something is set. An older design has none and opens as before.
//!
//! A counterbore hole used to save a `bridge` length: two printing layers below the counterbore's
//! floor, built into the model. That flag now lives in the intent layer. This step takes it off
//! the hole and, in its place, saves a `print_bridge` item (state `on`) held by the hole's wall
//! face (`F<id>:bore:side:0`, and the floor `F<id>:cbore:base`; one item for each sketch point of
//! a hole at points) in an FDM setup it makes (named `FDM`) when the design has none, which
//! becomes the active setup when no setup is. The item names no body (the old design does not
//! say which body the hole cut): it is held by its face name alone and binds to the body that
//! has the face. The hole no longer builds the layers into the model; an export from the FDM
//! setup adds a floor there instead. The last release opens a design that has this with a
//! warning about the newer format and keeps what it can't read.
use serde_json::{Map, Value, json};

/// The face names a bridged hole's item is held by: the wall, then the floor of its counterbore.
fn faces(id: u64, role: Option<&str>) -> Vec<String> {
    let at = match role {
        Some(role) => format!("F{id}:{role}:"),
        None => format!("F{id}:"),
    };
    vec![format!("{at}bore:side:0"), format!("{at}cbore:base")]
}

pub fn step(v: &mut Value) -> crate::Result<()> {
    let mut found: Vec<Vec<String>> = Vec::new();
    if let Some(Value::Array(features)) = v.get_mut("features") {
        for feature in features {
            if feature.get("type").and_then(Value::as_str) != Some("hole") {
                continue;
            }
            let id = feature.get("id").and_then(Value::as_u64);
            let at_points = feature.get("points").and_then(Value::as_object).filter(|p| !p.get("single").and_then(Value::as_bool).unwrap_or(false));
            let has_points = at_points.is_some();
            let legacy = at_points.is_some_and(|p| p.get("legacy_face_roles").and_then(Value::as_bool).unwrap_or(false));
            let ids: Vec<String> = at_points
                .and_then(|p| p.get("ids"))
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let Some(hole) = feature.get_mut("hole").and_then(Value::as_object_mut) else { continue };
            // Gone from the hole whatever it said: the feature no longer carries it.
            let bridged = hole.remove("bridge").is_some_and(|b| !b.is_null());
            let (true, Some(id)) = (bridged && hole.get("type").and_then(Value::as_str) == Some("counterbore"), id) else { continue };
            if has_points && !legacy && !ids.is_empty() {
                found.extend(ids.iter().map(|p| faces(id, Some(&crate::eval::hole_point_role(p)))));
            } else {
                found.push(faces(id, None));
            }
        }
    }
    if found.is_empty() {
        return Ok(());
    }
    let Some(root) = v.as_object_mut() else { return Ok(()) };
    let intent = root.entry("manufacturing_intent").or_insert_with(|| Value::Object(Map::new()));
    let Some(intent) = intent.as_object_mut() else { return Ok(()) };
    // The FDM setup the items belong to: the first one there is, else a new one.
    let setups = intent.entry("setups").or_insert_with(|| Value::Array(Vec::new()));
    let Some(setups) = setups.as_array_mut() else { return Ok(()) };
    let existing = setups.iter().find(|s| s.get("process").and_then(Value::as_str) == Some("fdm")).and_then(|s| s.get("id")).and_then(Value::as_str);
    let setup_id = match existing {
        Some(id) => id.to_string(),
        None => {
            let taken = |id: &str| setups.iter().any(|s| s.get("id").and_then(Value::as_str) == Some(id));
            let id = (1..).map(|n| format!("setup-{n}")).find(|id| !taken(id)).unwrap_or_default();
            let name =
                if setups.iter().any(|s| s.get("name").and_then(Value::as_str) == Some("FDM")) { format!("FDM ({id})") } else { "FDM".to_string() };
            setups.push(json!({"id": id, "name": name, "process": "fdm"}));
            id
        }
    };
    if intent.get("active_setup").is_none_or(Value::is_null) {
        intent.insert("active_setup".into(), Value::String(setup_id));
    }
    let items = intent.entry("items").or_insert_with(|| Value::Array(Vec::new()));
    let Some(items) = items.as_array_mut() else { return Ok(()) };
    for target in found {
        let wall = target.first().cloned().unwrap_or_default();
        let held = items.iter().any(|x| {
            x.get("kind").and_then(Value::as_str) == Some("print_bridge")
                && x.get("target").and_then(|t| t.get("faces")).and_then(Value::as_array).and_then(|f| f.first()).and_then(Value::as_str)
                    == Some(wall.as_str())
        });
        if !held {
            items.push(json!({
                "id": format!("print_bridge::{wall}"),
                "kind": "print_bridge",
                "target": {"body": "", "faces": target},
                "state": "on",
            }));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_bridged_counterbore_becomes_an_item_in_an_fdm_setup_and_the_hole_loses_the_flag() {
        let mut v = json!({"features": [
            {"id": 4, "type": "box"},
            {"id": 7, "type": "hole", "hole": {"type": "counterbore", "cb_diameter": "12 mm", "cb_depth": "3 mm", "bridge": "0.2 mm"}},
            {"id": 9, "type": "hole", "hole": {"type": "counterbore", "cb_diameter": "12 mm", "cb_depth": "3 mm"}},
            {"id": 11, "type": "hole", "points": {"sketch": 3, "ids": ["p1", "p2"]}, "hole": {"type": "counterbore", "cb_diameter": "12 mm", "cb_depth": "3 mm", "bridge": "0.2 mm"}},
        ]});
        super::step(&mut v).unwrap();
        for f in v["features"].as_array().unwrap() {
            assert!(f.get("hole").is_none_or(|h| h.get("bridge").is_none()), "{f}");
        }
        let intent = &v["manufacturing_intent"];
        assert_eq!(intent["setups"], json!([{"id": "setup-1", "name": "FDM", "process": "fdm"}]));
        assert_eq!(intent["active_setup"], "setup-1");
        let items = intent["items"].as_array().unwrap();
        assert_eq!(items.len(), 3, "{items:?}");
        assert_eq!(items[0]["kind"], "print_bridge");
        assert_eq!(items[0]["state"], "on");
        assert_eq!(items[0]["target"]["faces"], json!(["F7:bore:side:0", "F7:cbore:base"]));
        assert_eq!(items[1]["target"]["faces"][0], "F11:point:p1:bore:side:0");
        assert_eq!(items[2]["target"]["faces"][0], "F11:point:p2:bore:side:0");
        // Running it again changes nothing.
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
    }

    #[test]
    fn the_first_fdm_setup_there_is_takes_the_items_and_a_design_without_the_flag_is_untouched() {
        let mut v = json!({
            "features": [{"id": 2, "type": "hole", "hole": {"type": "counterbore", "bridge": "0.3 mm"}}],
            "manufacturing_intent": {"setups": [{"id": "a", "name": "Mill", "process": "cnc"}, {"id": "b", "name": "Printer", "process": "fdm"}], "active_setup": "a"},
        });
        super::step(&mut v).unwrap();
        assert_eq!(v["manufacturing_intent"]["setups"].as_array().unwrap().len(), 2);
        assert_eq!(v["manufacturing_intent"]["active_setup"], "a", "an active setup stays");
        assert_eq!(v["manufacturing_intent"]["items"].as_array().unwrap().len(), 1);
        let mut plain = json!({"features": [{"id": 2, "type": "hole", "hole": {"type": "counterbore"}}]});
        let before = plain.clone();
        super::step(&mut plain).unwrap();
        assert_eq!(plain, before);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
