//! Move Control Points (`surface.move_control_points`): a timeline feature that moves picked
//! control points of one B-spline face, saved in the design and run again when it rebuilds
//! (#26034, step 3). The picks are indices into the net `model.control_net` reads.

use serde_json::Value;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::{BodyName, ControlPointFalloff, ControlPointPicks, Expr, FacePick, FeatureKind, NetCounts};

use super::CommandSpec;
use super::features::{add_feature, check_expr};
use crate::kernel::nets::MAX_NET_POINTS;
use crate::params::{bad, expr_problem, str_, vec3};
use crate::schema::control_points::MoveControlPointsParams;
use crate::schema::features::FeatureResult;
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const MOVE_CONTRACT: TypedContract<MoveControlPointsParams> = TypedContract::new();

/// The largest falloff radius, in index steps.
const MAX_FALLOFF_RADIUS: u32 = 4096;

/// The most picks a call lists (points, rows or columns).
const MAX_PICKS: usize = 10_000;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(
    "surface.move_control_points",
    "Move Control Points",
    crate::checked!("surface.move_control_points", move_points),
)
.begins_edit()
.icon("spline_cv")
.contract(&MOVE_CONTRACT)
.output(output_schema_for::<FeatureResult>)
.params(
    "body: name; face: [x,y,z] a point on the face (in the body's own frame; it must lie on an untrimmed B-spline \
     surface with clamped knots: model.control_net says whether it is editable); points: {kind: points, points: [[u,v]…]} | \
     {kind: rows, rows: [u…]} | {kind: columns, columns: [v…]} | {kind: region, u: [first, last], v: [first, last]} \
     (indices into the net model.control_net reads, from 0); offset: [x, y, z] exprs (how far the picked points move, \
     in the body's frame); falloff?: {radius: 0..4096 index steps, shape?: smooth (default) | linear} (the points \
     around the picks move by a weight that falls with their index distance); name?. A timeline feature, saved in the \
     design and run again on rebuild: points tied to a moved one (a seam, a pole) move with it, and edges and \
     neighbours a moved boundary row touches follow it. If an earlier step later gives the face a net of another size, \
     the feature refuses rather than move other points",
)];

/// `p`'s `offset`: three length expressions.
fn offset(s: &Session, p: &Value, cmd: &str) -> Result<[Expr; 3]> {
    let message = "`offset` must be [x, y, z], each a number or an expression";
    let items = p.get("offset").and_then(Value::as_array).filter(|a| a.len() == 3).ok_or_else(|| bad(cmd, message))?;
    let mut out: [Expr; 3] = [Expr::new("0"), Expr::new("0"), Expr::new("0")];
    for (k, (slot, v)) in out.iter_mut().zip(items).enumerate() {
        let one = serde_json::json!({ "e": v });
        let e = crate::params::expr(&one, "e").ok_or_else(|| bad(cmd, format!("`offset[{k}]` {}", expr_problem(Some(v)))))?;
        check_expr(s, e.as_str(), Kind::Length, cmd, "offset")?;
        *slot = e;
    }
    Ok(out)
}

/// `p`'s `points`, as the design saves them.
fn picks(p: &Value, cmd: &str) -> Result<ControlPointPicks> {
    let v = p.get("points").ok_or_else(|| bad(cmd, "`points` is required"))?;
    let picks: ControlPointPicks = serde_json::from_value(v.clone()).map_err(|e| bad(cmd, format!("`points`: {e}")))?;
    let count = match &picks {
        ControlPointPicks::Points { points } => points.len(),
        ControlPointPicks::Rows { rows } => rows.len(),
        ControlPointPicks::Columns { columns } => columns.len(),
        ControlPointPicks::Region { .. } => 1,
    };
    if count == 0 || count > MAX_PICKS {
        return Err(bad(cmd, format!("`points` must pick 1 to {MAX_PICKS} points, rows or columns")));
    }
    Ok(picks)
}

/// `p`'s `falloff`, when given.
fn falloff(p: &Value, cmd: &str) -> Result<Option<ControlPointFalloff>> {
    let Some(v) = p.get("falloff").filter(|v| !v.is_null()) else { return Ok(None) };
    let f: ControlPointFalloff = serde_json::from_value(v.clone()).map_err(|e| bad(cmd, format!("`falloff`: {e}")))?;
    if f.radius > MAX_FALLOFF_RADIUS {
        return Err(bad(cmd, format!("`falloff.radius` must be 0 to {MAX_FALLOFF_RADIUS}")));
    }
    Ok(Some(ControlPointFalloff { radius: f.radius, shape: f.shape }))
}

/// `surface.move_control_points`: the feature, its picks checked against the face's net as it is
/// now, whose size it saves.
fn move_points(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.move_control_points";
    let body = str_(p, "body").ok_or_else(|| bad(cmd, "`body` is required"))?.to_string();
    let at = p.get("face").and_then(vec3).ok_or_else(|| bad(cmd, "`face` must be a point [x, y, z] on the face"))?;
    let points = picks(p, cmd)?;
    let offset = offset(s, p, cmd)?;
    let falloff = falloff(p, cmd)?;
    let net = {
        let state = s.model.state();
        let Some(mb) = state.body(&body) else {
            return Err(bad(cmd, super::no_body(&body, state.bodies.iter().map(|b| b.name.as_str()))));
        };
        let face = solidcraft_doc::appearance::face_index_at(mb, at).ok_or_else(|| bad(cmd, format!("no face of `{body}` at {at}")))?;
        let read = crate::kernel::nets::face_net(&mb.body, face, MAX_NET_POINTS).map_err(|r| bad(cmd, r.to_string()))?;
        if let Err(why) = &read.editable {
            return Err(bad(cmd, format!("the face's control net cannot be edited: {why}")));
        }
        let to_u32 = |n: usize| u32::try_from(n).map_err(|_| bad(cmd, "the face's net is too large"));
        NetCounts { u: to_u32(read.count[0])?, v: to_u32(read.count[1])? }
    };
    if let Some(why) = solidcraft_doc::control_point_picks_problem(&points, net) {
        return Err(bad(cmd, why));
    }
    let kind = FeatureKind::SurfaceMoveControlPoints { body: BodyName::from(body), face: FacePick(at), net, points, offset, falloff };
    add_feature(s, p, kind)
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
