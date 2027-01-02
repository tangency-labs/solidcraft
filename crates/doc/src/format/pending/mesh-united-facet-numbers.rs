//! Where parts of a mesh that run through each other are united, Convert Mesh names the faces by the
//! numbers of the mesh's facets under a digest of their own (`solidcraft-mesh-reconstruction-v7`,
//! #33613). Under the old one, v6, a name counts the facets in a design up to format 100, whose
//! builds united no parts, and the places in the united solid in one of format 101 to 110 (0.72.0 to 0.80.0). A
//! conversion of such a design keeps its names: it is given `united_faces` (`facets` or `places`) as
//! the design is read, by the design's format, which a step does not see, so there is no step. A
//! conversion without the field uses v7; one whose mesh has no united parts keeps v6 either way.
//! One given it gets `parts_unsettled` too: its parts stay as they were until the open design is seen to find all
//! its faces with them united (`mesh_parts.rs`). Where it does not, `united_faces` becomes `apart`: the
//! facets are counted, and the parts stay shells of their own.
//! 0.73.0 to 0.80.0 kept the parts of a design from up to format 100 apart and
//! marked the conversion `parts_apart` (`v102/mesh-convert-parts-apart.rs`). Its names count the facets
//! still, whatever format the design has now, so this step puts `facets` in the mark's place.
//! The last release warns about the newer format number, opens what it can read and keeps the rest:
//! it finds no face by a v7 name and says so.
use serde_json::Value;

use crate::DocError;

pub const EACH_FEATURE: &[&str] = &["parts_apart"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    if features.len() > crate::document::MAX_FEATURES {
        return Err(DocError::Invalid("document too large".into()));
    }
    for f in features.iter_mut().filter_map(Value::as_object_mut) {
        if f.get("type").and_then(Value::as_str) == Some("mesh_convert") && f.remove("parts_apart") == Some(Value::Bool(true)) {
            f.insert("united_faces".into(), Value::String("facets".into()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    /// What `united_faces` the conversion of a design has once a design of format `tag` without
    /// it is read, and that saving and reading it again keeps that.
    fn read(tag: &str) -> Value {
        read_with(tag, "")
    }

    /// [`read`], the conversion saved with `more` of its own.
    fn read_with(tag: &str, more: &str) -> Value {
        let saved = format!(
            r#"{{"format":"solidcraft/{tag},"name":"A","units":"mm","params":[],"features":[{{"id":1,"name":"ConvertMesh1","type":"mesh_convert","body":"Mesh","tolerance":"0.05 mm"{more}}}],"next_id":2}}"#
        );
        let opened = crate::format::read(&saved).unwrap();
        let again = crate::format::read(&opened.to_json()).unwrap();
        assert_eq!(again.features, opened.features, "{tag}");
        let kind = serde_json::to_value(&opened.features[0].kind).unwrap();
        // Nobody has looked yet whether an older design's parts can be united.
        assert_eq!(kind["parts_unsettled"] == true, !kind["united_faces"].is_null(), "{tag}");
        kind["united_faces"].clone()
    }

    #[test]
    fn a_conversion_keeps_what_its_design_named_united_faces_by() {
        assert_eq!(read("22\""), json!("facets"), "held whole to be upgraded");
        assert_eq!(read("100\""), json!("facets"), "0.71.0");
        assert_eq!(read("101\""), json!("places"), "0.72.0");
        assert_eq!(read(r#"102","format_pending":["kept-body-faces"]"#), json!("places"), "a build between 0.72.0 and 0.73.0");
        assert_eq!(read("102\""), json!("places"), "0.73.0");
        assert_eq!(read("103\""), json!("places"), "0.74.0");
        assert_eq!(read("104\""), json!("places"), "0.75.0");
        assert_eq!(read("105\""), json!("places"), "0.76.0");
        assert_eq!(read("108\""), json!("places"), "0.78.0");
        assert_eq!(read("109\""), json!("places"), "0.79.0");
        assert_eq!(read("110\""), json!("places"), "0.80.0");
        let own = format!(r#"{}","format_pending":{}"#, crate::format::FORMAT, json!(crate::format::pending_names()));
        assert_eq!(read(&own), Value::Null, "this build");
    }

    /// A design of 0.71.0 saved by 0.73.0, or a build shortly before it, has that build's format, but its
    /// names count the facets. The mark is gone once it is read; a conversion without it was made of
    /// united parts.
    #[test]
    fn a_conversion_whose_parts_were_kept_apart_names_facets() {
        let between = r#"102","format_pending":["mesh-convert-parts-apart"]"#;
        assert_eq!(read_with(between, r#","parts_apart":true"#), json!("facets"));
        assert_eq!(read_with(between, r#","parts_apart":false"#), json!("places"));
        assert_eq!(read(between), json!("places"));
        assert_eq!(read_with("102\"", r#","parts_apart":true"#), json!("facets"), "0.73.0");
        assert_eq!(read_with("104\"", r#","parts_apart":true"#), json!("facets"), "0.75.0");
        assert_eq!(read_with("105\"", r#","parts_apart":true"#), json!("facets"), "0.76.0");
        let mut v = json!({"features": [
            {"id": 1, "type": "mesh_convert", "body": "A", "parts_apart": true},
            {"id": 2, "type": "mesh_convert", "body": "B"},
            {"id": 3, "type": "extrude", "parts_apart": true},
            7
        ]});
        super::step(&mut v).unwrap();
        assert_eq!(v["features"][0], json!({"id": 1, "type": "mesh_convert", "body": "A", "united_faces": "facets"}));
        assert_eq!(v["features"][1], json!({"id": 2, "type": "mesh_convert", "body": "B"}));
        assert_eq!(v["features"][2]["parts_apart"], json!(true));
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once, "a second run changes nothing");
        super::step(&mut json!({})).unwrap();
    }
}
