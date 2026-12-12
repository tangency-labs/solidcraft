//! An extrude's `to` / `from` point stored with a construction plane or point (`extent.to_ref`,
//! `extent.from_ref`, #8527) is only a point on the reference, so it names no face: `face_names`
//! holds no entry for it. Before, it named the face of a body it happened to lie on, and the
//! extrude asked for that face to be picked again once the face was gone, though the reference
//! alone says where the extrude ends. As an older design opens, the entries of such points are
//! taken out of `face_names` (To, From and the second side's To keep that order), so the names
//! left still belong to their picks. The last release warns about the newer format number and
//! opens the design. It reads such a point as a face pick again: where a From face pick follows a
//! To reference, it pairs the From face's name with the To point, and may ask for a face to be
//! picked again. A design this build saves, edited and saved again by the last release, holds
//! such a name once more but no longer runs this step: the same pairing can happen there.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        if !matches!(feature.get("type").and_then(Value::as_str), Some("extrude" | "surface_extrude")) {
            continue;
        }
        let Some(extent) = feature.get("extent") else { continue };
        let has = |key: &str| extent.get(key).is_some_and(|x| !x.is_null());
        let (to, from) = (has("to"), has("from"));
        // The slots of the face names, in their order: To, then From.
        let mut gone = Vec::new();
        if to && has("to_ref") {
            gone.push(0);
        }
        if from && has("from_ref") {
            gone.push(usize::from(to));
        }
        let Some(names) = feature.get_mut("face_names").and_then(Value::as_array_mut) else { continue };
        for i in gone.into_iter().rev() {
            if i < names.len() {
                names.remove(i);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn the_names_of_points_on_references_are_taken_out() {
        let r = json!({"plane": {"feature": 3}});
        let mut v = json!({"features": [
            {"type": "extrude", "extent": {"to": [0, 0, 5], "to_ref": r, "from": [1, 1, 0]}, "face_names": ["F1:top", "F2:bottom"]},
            {"type": "extrude", "extent": {"to": [0, 0, 5], "from": [1, 1, 0], "from_ref": r, "to2": [2, 2, 2]}, "face_names": ["F1:top", "", "F3:x"]},
            {"type": "extrude", "extent": {"to": [0, 0, 5], "to_ref": r, "from": [1, 1, 0], "from_ref": r}, "face_names": ["F1:top", "F2:bottom"]},
            {"type": "extrude", "extent": {"to": [0, 0, 5], "from": [1, 1, 0]}, "face_names": ["F1:top", "F2:bottom"]},
            {"type": "extrude", "extent": {"to": [0, 0, 5], "to_ref": r}},
            {"type": "hole", "to": [0, 0, 5], "to_ref": r, "face_names": ["F1:top", "F2:bottom"]}
        ]});
        super::step(&mut v).unwrap();
        let names: Vec<_> = v["features"].as_array().unwrap().iter().map(|f| f.get("face_names").cloned()).collect();
        assert_eq!(
            names,
            [
                Some(json!(["F2:bottom"])),
                Some(json!(["F1:top", "F3:x"])),
                Some(json!([])),
                Some(json!(["F1:top", "F2:bottom"])),
                None,
                Some(json!(["F1:top", "F2:bottom"]))
            ]
        );
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
