//! Split at Knot (`surface.split_at_knot`): one B-spline face split along the line where one of its
//! parameters has a value, a knot's or any other (`kernel::nets::split_at_parameter`), each piece on
//! a surface of its own where its edges all follow parameter lines. One feature and one undo step.
//! The face is found as Edit Face finds its.

use std::collections::HashSet;

use serde_json::Value;
use solidcraft_doc::{BodyName, FacePick, FeatureKind, KnotDirection, NetMadeOn};

use super::CommandSpec;
use super::features::add_feature;
use crate::params::bad;
use crate::schema::control_net::Uv;
use crate::schema::edit_face::{BODY, FACE, edit_face_pick};
use crate::schema::split_at_knot::{DIRECTION, SplitAlong, SplitAtKnotParams, SplitAtKnotResult, SplitPiece, VALUE, split_along, split_value};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CONTRACT: TypedContract<SplitAtKnotParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new("surface.split_at_knot", "Split at Knot", crate::checked!("surface.split_at_knot", split_at_knot))
        .begins_edit()
        .at("SURFACE", "MODIFY")
        .icon("surface_split_at_knot")
        .contract(&CONTRACT)
        .output(output_schema_for::<SplitAtKnotResult>)
        .params(concat!(
            "face: [x,y,z] a point on the face | {\"name\": face name from model.faces}; body?: name (narrows the pick to its faces); \
     direction: u | v (the parameter the line holds, as model.control_net reads its knots: u splits the face into a part at \
     smaller u and one at larger u); value: a number on the face's own parameters, strictly between its ends (a knot of \
     model.control_net's distinct_knots, or any value between two)",
            feature_common_doc!(),
            ". Splits one B-spline face along that line, which is exact: a row of the face's own net with the knot inserted (no \
     fit). The two pieces share it as one edge, and a piece whose edges all follow parameter lines gets a surface of its \
     own, the same points at the same parameters, a net surface.edit_face and surface.rebuild can take (each checks the piece \
     itself). surface.match works on a whole surface body, not on one piece: it refuses a solid, and of a sheet it leaves only \
     the matched face. The body's shape, volume and other faces stay. Splitting \
     at a crease (a knot repeated degree times) leaves a smooth net on each side. A trimmed face is split too; a piece with an \
     edge that follows no parameter line, or one that goes the whole way round a surface on periodic knots, keeps the whole \
     surface under it, with a warning. Refused: not_spline (a plane or \
     cylinder has no net: surface.convert_to_nurbs gives it one), knot_outside (with the ends), no_cut. The split makes the \
     body again, which can put the pieces of a converted cylinder back on their cylinder: the shape stays exact, but such a \
     piece has no net to read and is not in faces. → the feature's result, plus body and \
     faces [{face, face_name, trimmed, degree {u,v}, count {u,v}}], the pieces that have a net (trimmed: \
     the whole surface is still under it, and the net edits refuse it)",
        ))];

/// `surface.split_at_knot`: the face at `face` split where its `direction` is `value`.
fn split_at_knot(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.split_at_knot";
    // Every parameter is read, and refused with its own message, before the model is.
    let body = crate::schema::control_net::body_name(p.get("body")).ok_or_else(|| bad(cmd, BODY))?;
    let face = edit_face_pick(p.get("face")).ok_or_else(|| bad(cmd, FACE))?;
    let direction = split_along(p.get("direction")).ok_or_else(|| bad(cmd, DIRECTION))?;
    let value = split_value(p.get("value")).ok_or_else(|| bad(cmd, VALUE))?;
    let ((model_name, at, mb, fi), _) = super::edit_face::picked_face(s, cmd, body, &face)?;
    let net = crate::kernel::nets::face_net(&mb.body, fi, usize::MAX).map_err(|why| bad(cmd, format!("{why} ({})", why.code())))?;
    let kind = FeatureKind::SurfaceSplitAtKnot {
        body: BodyName::from(model_name.clone()),
        face: FacePick(at),
        direction: match direction {
            SplitAlong::U => KnotDirection::U,
            SplitAlong::V => KnotDirection::V,
        },
        value,
        made_on: NetMadeOn::of(&mb, fi, at, &net),
    };
    let mut out = add_feature(s, p, kind)?;
    let after = s.model.state();
    let split = after.body(&model_name).ok_or_else(|| bad(cmd, format!("no body `{model_name}` after the split")))?;
    // The other faces keep their names; the pieces' say the side.
    let before: HashSet<String> = solidcraft_doc::naming::face_names(&mb).iter().cloned().collect();
    let faces = solidcraft_doc::naming::face_names(split)
        .iter()
        .enumerate()
        .filter(|(_, name)| !before.contains(*name))
        .filter_map(|(face, name)| {
            let net = crate::kernel::nets::face_net(&split.body, face, usize::MAX).ok()?;
            Some(SplitPiece { face, face_name: name.clone(), trimmed: net.trimmed, degree: Uv::from(net.degree), count: Uv::from(net.count) })
        })
        .collect::<Vec<_>>();
    let faces = serde_json::to_value(faces).map_err(|e| EngineError::Other(e.to_string()))?;
    if let Some(o) = out.as_object_mut() {
        o.insert("body".into(), Value::String(model_name));
        o.insert("faces".into(), faces);
    }
    Ok(out)
}
