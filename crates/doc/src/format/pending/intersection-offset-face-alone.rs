//! An intersection curve on a picked freeform face takes the faces joined smoothly to it as well,
//! and now does so where the face keeps its offset (`Face::keeps_offset`), as it does on the same
//! offset held as a plain spline (#32919). 0.73.0 took such a face, which Thicken makes, alone and
//! left the rest of the curve out. This step marks every saved `intersection` sketch link
//! `offset_face_alone`, which takes a face that keeps its offset as 0.73.0 did, so the curve and
//! what was built on it stay as saved; on any other face the mark says nothing. A link made from
//! now on saves none. An offset that keeps its definition only since (made again where the saved
//! one was) is left out by the mark as well, so a marked curve that leaves faces out says so
//! (`Resolved::offset_faces_left_out`), whichever offset it is on. The last release warns about the
//! newer format number and opens the design; it does not know the mark and takes every such face
//! alone, the way the mark asks for.
use serde_json::Value;

pub const EACH_FEATURE: &[&str] = &["intersection"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for feature in features {
        let links = feature.get_mut("sketch").and_then(|s| s.get_mut("links")).and_then(Value::as_array_mut);
        for link in links.into_iter().flatten() {
            let Some(source) = link.get_mut("source").and_then(Value::as_object_mut) else { continue };
            if source.get("type").and_then(Value::as_str) == Some("intersection") {
                source.insert("offset_face_alone".into(), Value::Bool(true));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn saved_intersection_curves_are_marked_and_nothing_else() {
        let face = json!({"type": "face", "body": "Q", "at": [0, 0, 0]});
        let mut v = json!({"features": [
            {"type": "sketch", "sketch": {"links": [
                {"id": "j1", "source": {"type": "intersection", "a": face, "b": {"type": "body", "body": "F"}}},
                {"id": "j2", "source": face}
            ]}},
            {"type": "sketch", "sketch": {"curves": []}},
            {"type": "extrude", "operation": "intersection"}
        ]});
        super::step(&mut v).unwrap();
        let links = &v["features"][0]["sketch"]["links"];
        let marked = json!({"type": "intersection", "a": face, "b": {"type": "body", "body": "F"}, "offset_face_alone": true});
        assert_eq!((&links[0]["source"], &links[1]["source"]), (&marked, &face));
        assert_eq!(v["features"][2], json!({"type": "extrude", "operation": "intersection"}));
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
