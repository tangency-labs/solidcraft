//! Contract for the command in `cmd/face_dxf.rs`. It replies as `sketch.export_dxf` does.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};

use super::sheet::{DxfLayersParam, DxfUnitsParam};
use super::types::Point3;

/// Save one flat face of a solid body as a 2D DXF drawing at its real size: to the file
/// `path`, or, without it, as text in the reply. The drawing has the face's outline and its
/// openings (the rim of a pocket or blind hole too), seen from outside the body, with lines, arcs,
/// circles, ellipses and splines written as themselves. The design is not changed.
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
    /// The drawing's units. Default: mm.
    #[serde(default)]
    pub units: Option<DxfUnitsParam>,
    /// Degrees to turn the drawing counter-clockwise, after `mirror`. Default: 0.
    #[serde(default)]
    #[schemars(range(min = -360.0, max = 360.0))]
    pub angle: Option<f64>,
    /// Flip the drawing left to right, as the face looks from inside the body. Default: false.
    #[serde(default)]
    pub mirror: Option<bool>,
    /// Where the drawing's 0,0 is. Default: model.
    #[serde(default)]
    pub origin: Option<FaceDxfOrigin>,
    /// single: everything on layer 0. roles: the openings on layer CUT, then the outline on
    /// OUTLINE. Default: single.
    #[serde(default)]
    pub layers: Option<DxfLayersParam>,
}

/// A face drawing's 0,0, in any case (read by `face_dxf::Layout`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FaceDxfOrigin {
    /// The model origin seen square to the face.
    Model,
    /// The lower-left corner of the box around the drawing, as it is turned.
    Corner,
}

impl<'de> Deserialize<'de> for FaceDxfOrigin {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match String::deserialize(d)?.to_ascii_lowercase().as_str() {
            "model" => Ok(FaceDxfOrigin::Model),
            "corner" => Ok(FaceDxfOrigin::Corner),
            _ => Err(D::Error::custom("must be model or corner")),
        }
    }
}

impl JsonSchema for FaceDxfOrigin {
    fn schema_name() -> Cow<'static, str> {
        "FaceDxfOrigin".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "model: the model origin seen square to the face. corner: the lower-left corner of the box around the drawing. In any case.",
            "type": "string",
            "pattern": "^([Mm][Oo][Dd][Ee][Ll]|[Cc][Oo][Rr][Nn][Ee][Rr])$"
        })
    }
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
        assert_keys(input_schema_for::<ExportFaceDxfParams>(), &["angle", "body", "layers", "mirror", "origin", "path", "point", "units"]);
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
            (json!({"body": "Block", "point": [10, 5, 5], "units": "cm"}), "units"),
            (json!({"body": "Block", "point": [10, 5, 5], "angle": 361}), "angle"),
            (json!({"body": "Block", "point": [10, 5, 5], "angle": "90"}), "angle"),
            (json!({"body": "Block", "point": [10, 5, 5], "mirror": 1}), "mirror"),
            (json!({"body": "Block", "point": [10, 5, 5], "origin": "middle"}), "origin"),
            (json!({"body": "Block", "point": [10, 5, 5], "layers": "CUT"}), "layers"),
        ] {
            let e = s.execute("file.export_face_dxf", &params).unwrap_err().to_string();
            assert!(e.contains(says), "{params}: {e}");
        }
    }
}
