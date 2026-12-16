//! Move Control Points (`surface.move_control_points`): a timeline feature that moves picked
//! control points of one B-spline face, saved in the design and run again when it rebuilds
//! (#26034, step 3). The picks are indices into the net `model.control_net` reads.
//!
//! The face is found as `model.control_net` finds it (a point where it is shown, its name or its
//! index), and its net is read on the body as its own component models it, the frame the feature
//! runs in. The feature's own evaluation is the one edit: a refusal is the feature's error, and
//! the reply's counts are read back from the evaluated state.

use serde_json::Value;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::{BodyName, ControlPointFalloff, ControlPointPicks, FacePick, FalloffShape, FeatureKind, NetCounts, NetKnots};

use super::CommandSpec;
use super::control_net::{face_name, in_component, locate};
use super::features::{add_feature_local, check_expr};
use crate::kernel::nets::MAX_NET_POINTS;
use crate::params::bad;
use crate::schema::control_net::NetFace;
use crate::schema::control_points::{ControlPointPicksParam, FalloffParam, FalloffShapeParam, MoveControlPointsParams, MoveControlPointsResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const MOVE_CONTRACT: TypedContract<MoveControlPointsParams> = TypedContract::new();

/// The largest falloff radius, in index steps.
const MAX_FALLOFF_RADIUS: u32 = 4096;

/// The most picks a call lists (points, rows or columns).
const MAX_PICKS: usize = 10_000;

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new("surface.move_control_points", "Move Control Points", crate::checked!("surface.move_control_points", move_points))
        .begins_edit()
        .icon("surface_fair")
        .contract(&MOVE_CONTRACT)
        .output(output_schema_for::<MoveControlPointsResult>)
        .params(
            "face: [x,y,z] a point on the face | {\"name\": face name from model.faces} | {\"index\": k} (needs `body`), \
     as model.control_net takes it; body?: name; points: {kind: points, points: [[u,v]…]} | {kind: rows, rows: [u…]} | \
     {kind: columns, columns: [v…]} | {kind: region, u: [first, last], v: [first, last]} (indices into the net \
     model.control_net reads, from 0); offset: [x, y, z] length exprs (how far the picked points move, in the body's \
     own component frame); falloff?: {radius: 0..4096 index steps, shape?: smooth (default) | linear} (the points \
     around the picks move by a weight that falls with their index distance: smooth is 1 - (3s² - 2s³), s = \
     steps / (radius + 1), so 0.5 one step from a pick at radius 1); name?. A timeline feature, saved in the design \
     and run again on rebuild: points tied to a moved one (a seam, a pole) move with it, and edges and neighbours a \
     moved boundary row touches follow it. The face must be an untrimmed, clamped B-spline face. If an earlier step \
     later changes the face's net (size, degree or knots), or the named face is gone, the feature refuses rather \
     than move other points. → the feature's result, plus body, face, face_name, moved_points, largest_move_mm and \
     changed_faces (only these faces are marked modified; every face keeps its name)",
        )];

/// The design's picks for the contract's.
fn picks(p: &ControlPointPicksParam) -> ControlPointPicks {
    match p.clone() {
        ControlPointPicksParam::Points { points } => ControlPointPicks::Points { points },
        ControlPointPicksParam::Rows { rows } => ControlPointPicks::Rows { rows },
        ControlPointPicksParam::Columns { columns } => ControlPointPicks::Columns { columns },
        ControlPointPicksParam::Region { u, v } => ControlPointPicks::Region { u, v },
    }
}

/// How many picks `p` lists: a region is one.
fn pick_count(p: &ControlPointPicks) -> usize {
    match p {
        ControlPointPicks::Points { points } => points.len(),
        ControlPointPicks::Rows { rows } => rows.len(),
        ControlPointPicks::Columns { columns } => columns.len(),
        ControlPointPicks::Region { .. } => 1,
    }
}

/// The design's falloff for the contract's.
fn falloff(f: FalloffParam) -> ControlPointFalloff {
    let shape = match f.shape {
        Some(FalloffShapeParam::Linear) => FalloffShape::Linear,
        Some(FalloffShapeParam::Smooth) | None => FalloffShape::Smooth,
    };
    ControlPointFalloff { radius: f.radius, shape }
}

/// `surface.move_control_points`: the feature, its picks checked against the face's net as it is
/// now, whose size, degree and knots it saves.
fn move_points(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.move_control_points";
    // Every parameter is read by the contract's own types, and refused with its message, before
    // the model is.
    let params: MoveControlPointsParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let points = picks(&params.points);
    let count = pick_count(&points);
    if count == 0 || count > MAX_PICKS {
        return Err(bad(cmd, format!("`points` must pick 1 to {MAX_PICKS} points, rows or columns")));
    }
    let falloff = params.falloff.map(falloff);
    if falloff.is_some_and(|f| f.radius > MAX_FALLOFF_RADIUS) {
        return Err(bad(cmd, format!("`falloff.radius` must be 0 to {MAX_FALLOFF_RADIUS}")));
    }
    let [x, y, z] = params.offset.clone().map(|e| e.0);
    for (k, e) in [&x, &y, &z].into_iter().enumerate() {
        check_expr(s, e.as_str(), Kind::Length, cmd, &format!("offset[{k}]"))?;
    }
    // The face as model.control_net finds it, among the bodies where they are shown; its net as
    // the body's own component models it, where the feature runs.
    let world = s.world_state()?;
    let model = s.model.state();
    let (shown, index) = locate(cmd, &world, params.body.as_deref(), &params.face)?;
    let own = in_component(cmd, &model, shown)?;
    let at = match &params.face {
        NetFace::Point(at) => *at,
        NetFace::Name(name) => solidcraft_doc::naming::named_face_point(&world, Some(shown.name.as_str()), name).map_err(|why| bad(cmd, why))?,
        NetFace::Index(k) => {
            let name = face_name(shown, *k)
                .filter(|n| !n.is_empty())
                .ok_or_else(|| bad(cmd, format!("face {k} has no name to find it by; pick it by a point")))?;
            solidcraft_doc::naming::named_face_point(&world, Some(shown.name.as_str()), &name).map_err(|why| bad(cmd, why))?
        }
    };
    // All three selectors resolve on the displayed occurrence. Store the pick once in
    // the definition's frame, even if a different component is active.
    let at = crate::frames::in_body_frame(s, &shown.name, at)
        .ok_or_else(|| bad(cmd, format!("cannot map the face into the frame of `{}`", shown.name)))?;
    let read = crate::kernel::nets::face_net(&own.body, index, MAX_NET_POINTS).map_err(|r| bad(cmd, format!("{r} ({})", r.code())))?;
    if let Err(why) = &read.editable {
        return Err(bad(cmd, format!("the face's control net cannot be edited: {why} ({})", why.code())));
    }
    let to_u32 = |n: usize| u32::try_from(n).map_err(|_| bad(cmd, "the face's net is too large"));
    let net = NetCounts { u: to_u32(read.count[0])?, v: to_u32(read.count[1])? };
    let degree = NetCounts { u: to_u32(read.degree[0])?, v: to_u32(read.degree[1])? };
    let [ku, kv] = read.knots;
    if let Some(why) = solidcraft_doc::control_point_picks_problem(&points, net) {
        return Err(bad(cmd, why));
    }
    let body = own.name.clone();
    let kind = FeatureKind::SurfaceMoveControlPoints {
        body: BodyName::from(body.clone()),
        face: FacePick(at),
        net,
        degree,
        knots: NetKnots { u: ku, v: kv },
        points,
        offset: [x, y, z],
        falloff,
    };
    // The feature's own evaluation is the one edit: its report is read back from the evaluated
    // state, and a refusal is the feature's error.
    let mut out = add_feature_local(s, p, kind)?;
    let id = out.get("feature").and_then(Value::as_u64);
    let report = id
        .and_then(|id| s.model.result(id).and_then(|res| res.state.control_points_report(id)).cloned())
        .ok_or_else(|| bad(cmd, "the move made no report"))?;
    let after = s.model.state();
    let moved = after.body(&body).ok_or_else(|| bad(cmd, format!("no body `{body}` after the move")))?;
    let json = |v: serde_json::Result<Value>| v.map_err(|e| EngineError::Other(e.to_string()));
    if let Some(o) = out.as_object_mut() {
        o.insert("body".into(), Value::String(body.clone()));
        o.insert("face".into(), json(serde_json::to_value(report.face))?);
        o.insert("face_name".into(), json(serde_json::to_value(face_name(moved, report.face).filter(|n| !n.is_empty())))?);
        o.insert("moved_points".into(), json(serde_json::to_value(report.moved_points))?);
        o.insert("largest_move_mm".into(), json(serde_json::to_value(report.largest_move))?);
        o.insert("changed_faces".into(), json(serde_json::to_value(&report.changed_faces))?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use solidcraft_doc::FalloffShape;

    /// A falloff saved without a shape is smooth.
    #[test]
    fn a_falloff_s_shape_defaults_to_smooth() {
        let f: solidcraft_doc::ControlPointFalloff = serde_json::from_value(serde_json::json!({"radius": 2})).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(f.shape, FalloffShape::Smooth);
    }
}
