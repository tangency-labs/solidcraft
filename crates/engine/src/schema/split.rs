//! Contracts for Split Body and Split Face in `cmd/features.rs` (#13127). Both reply with the plain
//! feature reply, [`super::features::FeatureResult`].
//!
//! Each takes a cutting tool. A plane trim supplies its own ordered list. Among the original
//! splitting tools, the handler reads the first it finds in this order: a face of a body (`tool`),
//! a sketch, then a plane. A key that is `null` counts as not given. The
//! contracts check the form of every tool key a call gives, so in strict a call that gives a good
//! `tool` and a malformed `plane` is refused, where today the plane is ignored. A call that gives
//! no tool is the handler's to refuse, with its message for a missing `plane`; whether a body,
//! sketch, line or plane exists is the handler's to check too.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::check::whole;
use super::types::{Direction3, FaceRefs, FeatureCommon, FeatureRefList, PlaneParam, Point3, SketchRef, StringList, ToolFace, feature_common};

/// Cut a body into pieces along a plane, a face of another body (its surface extended), or sketch
/// curves (along the sketch's normal). Each piece becomes a body. A surface body split with
/// `tool_sheet` `body` is cut into its connected regions, each a surface body.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SplitBodyParams {
    /// The body to split, by name.
    #[serde(deserialize_with = "body")]
    pub body: String,
    /// More bodies, by name, that the same tool splits, each by a split of its own in the
    /// timeline, all in one undo step. All are split or none. The reply is the last split's, with
    /// the bodies of all of them. Not with `keep_name_at`, `trim_piece`, `name` or the names of
    /// new bodies, and not when a split is edited.
    #[serde(default)]
    pub more_bodies: Option<StringList>,
    /// The world point on or inside exactly one piece. That piece keeps the original body's name.
    /// Without it the largest piece keeps the name, or, where a whole solid cuts, the part inside
    /// the solid. Use it when keeping all pieces.
    #[serde(default)]
    pub keep_name_at: Option<Point3>,
    /// A face of a body to split along, its surface extended (a plane, a cylinder or a cone runs
    /// on by itself; a bounded surface, such as a spline's, is continued straight past the edges
    /// where its cut would end inside the body). Read when none of `sketch`, `line` and `curves`
    /// is given.
    #[serde(default)]
    pub tool: Option<ToolFace>,
    /// With `tool`: use only the face's infinite plane, which follows the face. The face must
    /// remain planar. Default: false, use its extended surface and its sheet.
    #[serde(default)]
    pub tool_plane: Option<bool>,
    /// With `tool`: what of the tool body cuts. `extended` (the default): the face's surface
    /// extended. `faces`: the `tool` face and the faces at `tool_faces`, exactly as they are, not
    /// extended. `body`: the whole tool body, exactly as it is: every face of a surface body, or a
    /// solid's boundary, which leaves the part inside the solid and the rest; it also splits
    /// a surface body, into the regions the tool bodies cut it into.
    #[serde(default)]
    pub tool_sheet: Option<ToolSheet>,
    /// With `tool_sheet` `faces`: a point on each other face of the tool body that cuts.
    #[serde(default)]
    pub tool_faces: Option<Vec<Point3>>,
    /// With `tool_sheet` `body`: more bodies, by name, that cut with the tool's body,
    /// each whole and exactly as it is. Each cuts the pieces it crosses through and must cut one.
    #[serde(default)]
    pub tool_bodies: Option<Vec<String>>,
    /// With `tool_sheet` `body`: upstream features (by id or name) whose live bodies cut
    /// alongside `tool` / `tool_bodies`, each whole and exactly as it is.
    #[serde(default)]
    pub tool_body_features: Option<FeatureRefList>,
    /// With `line` or `curves`: the sketch, by feature id (not its name), whose curves split the
    /// body.
    #[serde(default)]
    pub sketch: Option<SketchFeatureId>,
    /// With `sketch`: a curve's id. A straight line splits the body by the plane through it along
    /// the sketch's normal; any other curve (an arc, a spline) by the sheet it sweeps along the
    /// normal through the body, its open ends continued along their tangents past the body. The
    /// split follows the curve when the sketch changes.
    #[serde(default, deserialize_with = "line")]
    pub line: Option<String>,
    /// With `sketch`: more curve ids, joined end to end with `line` (when given) into one chain
    /// that splits the body as the sheet it sweeps, as for a single curve.
    #[serde(default, deserialize_with = "curves")]
    pub curves: Option<Vec<String>>,
    /// With `sketch`: true (the default) continues an open chain's ends along their tangents past
    /// the body; false cuts with the curves exactly as drawn, refused where they do not cut the
    /// body through.
    #[serde(default, deserialize_with = "extend")]
    pub extend: Option<bool>,
    /// With `sketch`: true (the default) cuts with each run of spans of one spline or ellipse as
    /// one face, so each side holds one face where the curve cut it; false a face per span, as
    /// splits saved before it keep.
    #[serde(default, deserialize_with = "whole_curves")]
    pub whole_curves: Option<bool>,
    /// The plane to split across. Read when none of `tool`, `sketch`, `line` and `curves` is given;
    /// then it is required.
    #[serde(default)]
    pub plane: Option<PlaneParam>,
    /// Ordered cutting planes for a plane trim. This is separate from the single
    /// `plane` input and the face and sketch tools.
    #[serde(default)]
    pub trim_planes: Option<Vec<TrimPlaneParam>>,
    /// The piece to keep. Omit it to split into all pieces for a preview.
    #[serde(default)]
    pub trim_piece: Option<TrimPieceParams>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Divide faces of a body along a plane, a face of another body (its surface extended), a
/// sketch's curves (along the sketch's normal) or a sketch's 3D curves (along the faces' normal
/// at them), without cutting the body: each face becomes several, and the body keeps its shape.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SplitFaceParams {
    /// The faces to split.
    pub faces: FaceRefs,
    /// The body the faces are on, by name: where faces of several bodies meet at a point, whose
    /// face it is. Default: the body each point or name finds.
    #[serde(default)]
    pub body: Option<String>,
    /// One body name per face pick, for a split across several bodies. Omit `body` when using this.
    #[serde(default)]
    #[schemars(length(min = 1, max = 1000))]
    pub face_bodies: Option<Vec<String>>,
    /// A face of a body to split along, its surface extended (a plane, a cylinder or a cone runs
    /// on by itself; a bounded surface, such as a spline's, is continued straight past the edges
    /// where its cut would end inside the faces).
    #[serde(default)]
    pub tool: Option<ToolFace>,
    /// A sketch, by id or name, whose curves split the faces along its normal. Read when no
    /// `tool` is given.
    #[serde(default)]
    pub sketch: Option<SketchRef>,
    /// With `sketch`: true joins its curves end to end first, so a closed loop of lines and arcs
    /// splits the faces along the loop only. Default: false, each curve on its own, an open one
    /// extended past its ends.
    #[serde(default)]
    pub loops: Option<bool>,
    /// With `sketch`: ids of its 3D curves (drawn lines, arcs and splines, included edges,
    /// intersection curves) that split instead of its planar curves, each on its own, an open one
    /// extended past its ends along its end tangents. Default: the planar curves, or every 3D
    /// curve of a sketch that has no planar curves.
    #[serde(default)]
    pub wires: Option<StringList>,
    /// With `sketch`: a non-zero direction `[x, y, z]` to sweep the curves along. Default: a
    /// planar curve along the sketch's normal, a 3D curve along the mean normal of the faces at
    /// it, a closed one that lies on the faces cutting them along itself only. A direction given
    /// sweeps it through all of `faces`: a loop on the front of a cylinder cuts the back too. A
    /// direction lying along the face all the way along a 3D curve is refused.
    #[serde(default)]
    pub direction: Option<Direction3>,
    /// The plane to split along. Read when neither `tool` nor `sketch` is given; then it is
    /// required.
    #[serde(default)]
    pub plane: Option<PlaneParam>,
    /// Give each face split along parameter lines of its B-spline surface (u or v constant) a
    /// surface of its own: the same points, over the face alone, as a net of four sides that
    /// `surface.edit_face` and `surface.rebuild` take, on a solid too. `surface.match` works on a
    /// whole surface body: it refuses a solid, and of a sheet it leaves only the matched face. A
    /// cut face with any other edge, a hole, or a whole turn of a surface on periodic knots keeps
    /// the whole surface under it, with a warning. The part of the surface outside the face is then gone: a later
    /// `surface.untrim` cannot bring it back, and a later `surface.extend` continues the face's
    /// own surface. Default: false, the whole surface kept under the face.
    #[serde(default)]
    pub shrink_surface: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// What of Split Body's tool body cuts (`tool_sheet`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolSheet {
    /// The tool face's surface, extended.
    Extended,
    /// The picked faces, exactly as they are.
    Faces,
    /// The whole tool body, a surface body or a solid, exactly as it is.
    Body,
}

/// A new plane or the exact definition of a plane from the split being edited.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged, deny_unknown_fields)]
pub enum TrimPlaneParam {
    /// Only in `timeline.redefine`: zero-based index in the original ordered list.
    Saved {
        saved_plane: usize,
    },
    Plane(PlaneParam),
}

/// One result of splitting a solid by the trim planes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrimPieceParams {
    /// One side per plane in selection order, true for the positive side.
    pub sides: Vec<bool>,
    /// A point in the body's frame to distinguish disconnected pieces on the same sides.
    #[serde(default)]
    pub at: Option<Point3>,
}

/// Split Body's `body`, with the handler's message for anything that isn't text.
fn body<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) => Ok(s),
        _ => Err(D::Error::custom(whole("`body` is required"))),
    }
}

/// Split Body's `line`, with the handler's message for anything that isn't text. `null` is no
/// line, as the handler reads it.
fn line<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s)),
        _ => Err(D::Error::custom(whole("`line` must name a curve of the sketch"))),
    }
}

/// Split Body's `extend`, with the handler's message for anything that isn't true or false. `null`
/// is the default, as the handler reads it.
fn extend<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole("`extend` must be true or false"))),
    }
}

/// Split Body's `whole_curves`, with the handler's message for anything that isn't true or false.
/// `null` is the default, as the handler reads it.
fn whole_curves<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole("`whole_curves` must be true or false"))),
    }
}

/// Split Body's `curves`, with the handler's message for anything that isn't a list of text.
/// `null` is no curves, as the handler reads it.
fn curves<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    let bad = || D::Error::custom(whole("`curves` must be a list of curve ids of the sketch"));
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Array(list) => list.into_iter().map(|c| c.as_str().map(str::to_string).ok_or_else(bad)).collect::<Result<_, _>>().map(Some),
        _ => Err(bad()),
    }
}

/// Split Body's `sketch`: a sketch's feature id, a whole number from 0 (read with
/// `Value::as_u64`). Unlike Split Face's [`SketchRef`], a name is refused, with the handler's
/// message. Whether a sketch has that id is the handler's to check.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SketchFeatureId(pub u64);

impl<'de> Deserialize<'de> for SketchFeatureId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?.as_u64().map(SketchFeatureId).ok_or_else(|| D::Error::custom(whole("`sketch` must be a sketch feature id")))
    }
}

impl JsonSchema for SketchFeatureId {
    fn schema_name() -> Cow<'static, str> {
        "SketchFeatureId".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A sketch's feature id.", "type": "integer", "minimum": 0, "maximum": u64::MAX})
    }
}
