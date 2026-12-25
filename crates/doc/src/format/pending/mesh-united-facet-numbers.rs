//! Where parts of a mesh that run through each other are united, Convert Mesh names the faces by the
//! numbers of the mesh's facets under a digest of their own (`solidcraft-mesh-reconstruction-v7`,
//! #33613). Under the old one, v6, a name counts the facets in a design up to format 100, whose
//! builds united no parts, and the places in the united solid in one of format 101 (0.72.0). A
//! conversion of such a design keeps its names: it is given `united_faces` (`facets` or `places`) as
//! the design is read, by the design's format, which a step does not see, so there is no step. A
//! conversion without the field uses v7; one whose mesh has no united parts keeps v6 either way.
//! The last release warns about the newer format number, opens what it can read and keeps the rest:
//! it finds no face by a v7 name and says so.

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    /// What `united_faces` the conversion of a design has once a design of format `tag` without
    /// it is read, and that saving and reading it again keeps that.
    fn read(tag: &str) -> Value {
        let saved = format!(
            r#"{{"format":"solidcraft/{tag},"name":"A","units":"mm","params":[],"features":[{{"id":1,"name":"ConvertMesh1","type":"mesh_convert","body":"Mesh","tolerance":"0.05 mm"}}],"next_id":2}}"#
        );
        let opened = crate::format::read(&saved).unwrap();
        let again = crate::format::read(&opened.to_json()).unwrap();
        assert_eq!(again.features, opened.features, "{tag}");
        serde_json::to_value(&opened.features[0].kind).unwrap()["united_faces"].clone()
    }

    #[test]
    fn a_conversion_keeps_what_its_design_named_united_faces_by() {
        assert_eq!(read("22\""), json!("facets"), "held whole to be upgraded");
        assert_eq!(read("100\""), json!("facets"), "0.71.0");
        assert_eq!(read("101\""), json!("places"), "0.72.0");
        assert_eq!(read(r#"102","format_pending":["kept-body-faces"]"#), json!("places"), "a build since, before this change");
        let own = format!(r#"{}","format_pending":{}"#, crate::format::FORMAT, json!(crate::format::pending_names()));
        assert_eq!(read(&own), Value::Null, "this build");
    }
}
