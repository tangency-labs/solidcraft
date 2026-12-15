//! Contract for the command in `cmd/face_dxf.rs`. It replies as `sketch.export_dxf` does.

use schemars::JsonSchema;
use serde::Deserialize;

use super::types::Point3;

/// Save one flat face of a solid body as a 2D DXF drawing at its real size, in mm: to the file
/// `path`, or, without it, as text in the reply. The drawing has the face's outline and its holes,
/// seen from outside the body, with lines, arcs, circles, ellipses and splines written as
/// themselves. Its 0,0 is the model origin seen square to the face. The design is not changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExportFaceDxfParams {
    /// The body, by name. Solid bodies only.
    pub body: String,
    /// A point on the flat face to export, in mm.
    pub point: Point3,
    /// The file to write. Default (also when blank): none, and the DXF text is returned.
    #[serde(default)]
    pub path: Option<String>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::ExportFaceDxfParams;
    use crate::Session;
    use crate::schema::input_schema_for;
    use crate::schema::tests::assert_keys;

    #[test]
    fn schemas_and_the_key_check_agree() {
        assert_keys(input_schema_for::<ExportFaceDxfParams>(), &["body", "path", "point"]);
    }

    #[test]
    fn bad_calls_say_what_is_wrong() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5, "body_name": "Block"})).unwrap_or_else(|e| panic!("{e}"));
        for (params, says) in [
            (json!({"point": [10, 5, 5]}), "body"),
            (json!({"body": "Block"}), "point"),
            (json!({"body": "Block", "point": "top"}), "point"),
            (json!({"body": "Bracket", "point": [10, 5, 5]}), "Bracket"),
            (json!({"body": "Block", "point": [10, 5, 5], "path": 7}), "path"),
        ] {
            let e = s.execute("file.export_face_dxf", &params).unwrap_err().to_string();
            assert!(e.contains(says), "{params}: {e}");
        }
    }
}
