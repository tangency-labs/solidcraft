//! A face attachment may save `moved_frame: true` (T-2073): the frame of a face named by its
//! history (a `lineage` certificate) then takes its body's in-place Moves too. 0.52.0 (format 75)
//! measured every such frame that way, since Forms (#8877) composed a Move into the body's source
//! frame; this build measures it without them again, as 0.51 and older did, so a sketch drawn on
//! a face of a moved body stays where it was drawn in a design of any of those releases. A design
//! of format 75 or later gets the field on each `lineage` attachment as it opens and keeps its
//! shape; designs of format 74 and older, and new attachments, are left without it. The last
//! release opens a design that has the field with a newer-format warning and ignores it: it
//! measures those frames with the Moves, as it always did.

use serde_json::Value;

use crate::Result;

/// The first format whose lineage frames took a body's in-place Moves (0.52.0, #8877).
const MOVED_LINEAGE_FRAMES: u32 = 75;

pub fn step(v: &mut Value) -> Result<()> {
    // The file's own format is still in it: upgrades never rewrite `format`, and a file without
    // one is format 1.
    let version = match v.get("format").and_then(Value::as_str) {
        Some(format) => crate::format::version_of(format),
        None => Some(1),
    };
    if version.is_none_or(|n| n < MOVED_LINEAGE_FRAMES) {
        return Ok(());
    }
    if let Some(features) = v.get_mut("features") {
        mark(features, 0);
    }
    Ok(())
}

/// Every face anchor under `v` (a sketch's plane, its base planes, a construction plane) whose
/// face is named by its history.
fn mark(v: &mut Value, depth: usize) {
    if depth > 64 {
        return;
    }
    match v {
        Value::Object(fields) => {
            if let Some(Value::Object(anchor)) = fields.get_mut("anchor")
                && anchor.get("target").and_then(|t| t.get("certificate")).and_then(|c| c.get("kind")).and_then(Value::as_str) == Some("lineage")
            {
                anchor.insert("moved_frame".into(), Value::Bool(true));
            }
            for (key, value) in fields.iter_mut() {
                if key != "anchor" && key != "sketch" {
                    mark(value, depth + 1);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| mark(item, depth + 1)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use serde_json::json;

    fn anchor(kind: &str) -> serde_json::Value {
        json!({"target": {"certificate": {"kind": kind}}, "coordinates": [0.0, 0.0], "x_axis": [1.0, 0.0]})
    }

    fn design(format: &str) -> serde_json::Value {
        json!({"format": format, "features": [
            {"type": "sketch", "plane": {"type": "face", "anchor": anchor("lineage")}},
            {"type": "sketch", "plane": {"type": "offset", "base": {"type": "face", "anchor": anchor("lineage")}}},
            {"type": "sketch", "plane": {"type": "face", "anchor": anchor("extrude_cap")}},
            {"type": "sketch", "plane": {"name": "XY", "type": "origin"}}
        ]})
    }

    fn marked(v: &serde_json::Value) -> Vec<bool> {
        let features = v["features"].as_array().unwrap();
        vec![
            features[0]["plane"]["anchor"]["moved_frame"] == json!(true),
            features[1]["plane"]["base"]["anchor"]["moved_frame"] == json!(true),
            features[2]["plane"]["anchor"]["moved_frame"] == json!(true),
        ]
    }

    #[test]
    fn lineage_attachments_of_0_52_and_later_keep_the_moves() {
        for format in ["solidcraft/75", "solidcraft/76", "solidcraft/77"] {
            let mut v = design(format);
            super::step(&mut v).unwrap();
            assert_eq!(marked(&v), [true, true, false], "{format}");
            assert!(v["features"][3]["plane"].get("anchor").is_none());
        }
    }

    #[test]
    fn attachments_saved_before_0_52_are_left_as_they_are() {
        for format in ["solidcraft/74", "solidcraft/52"] {
            let mut v = design(format);
            let before = v.clone();
            super::step(&mut v).unwrap();
            assert_eq!(v, before, "{format}");
        }
        let mut v = design("solidcraft/74");
        v.as_object_mut().unwrap().remove("format");
        let before = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, before);
    }
}
