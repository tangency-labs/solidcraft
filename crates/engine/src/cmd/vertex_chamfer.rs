//! Chamfered vertices: corners of a body cut off by a plane (`solid.vertex_chamfer`, #24590).
use serde_json::Value;
use solidcraft_doc::dogbone::MAX_LENGTH;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::{BodyName, Expr, FeatureKind, Position};

use super::CommandSpec;
use super::features::built_length;
use crate::params::{bad, req_expr, vec3};
use crate::schema::features::FeatureResult;
use crate::schema::vertex_chamfer::{VERTICES_MESSAGE, VertexChamferParams};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CONTRACT: TypedContract<VertexChamferParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new("solid.vertex_chamfer", "Vertex Chamfer", crate::checked!("solid.vertex_chamfer", vertex_chamfer))
        .begins_edit()
        .at("SOLID", "MODIFY")
        .icon("chamfer")
        .contract(&CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "vertices: [[x,y,z], …] (a point at each vertex to chamfer: a corner where exactly three straight edges meet; 1 to 1000); ",
            "distance: expr (how far along each edge from the vertex the cut passes: the plane through those three points takes the corner away, leaving one planar triangle; more than 0, at most each edge's length, and at a corner sharing an edge with another picked corner, their two distances along it at most that edge's length together); ",
            "distance2?: expr | distance3?: expr (unequal distances: `distance` goes along the edge leaving the vertex most along X, `distance2` along the one of the other two most along Y, `distance3` along the last; each defaults to `distance`); ",
            "body?: the body the vertices are on (default: the one nearest the first point). ",
            "Refused with the reason: a point at no vertex, a vertex picked twice, a vertex with other than three edges or with a curved edge, a distance out of range, overlapping cuts, and a corner that is concave or whose faces are not flat",
            feature_common_doc!(),
        ))];

/// A length given under `key`, checked and in range, or `None` where it is left out.
fn length(s: &Session, p: &Value, cmd: &str, key: &str) -> Result<Option<Expr>> {
    if !p.get(key).is_some_and(|v| !v.is_null()) {
        return Ok(None);
    }
    let e = req_expr(cmd, p, key)?;
    super::features::check_expr(s, &e, Kind::Length, cmd, key)?;
    let v = built_length(s, &e).map_err(|why| bad(cmd, format!("{key}: {why}")))?;
    if !(v.is_finite() && v > 0.0 && v <= MAX_LENGTH) {
        return Err(bad(cmd, format!("`{key}` must be more than 0 and at most {MAX_LENGTH} mm")));
    }
    Ok(Some(e))
}

fn vertex_chamfer(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.vertex_chamfer";
    let list = p.get("vertices").and_then(Value::as_array).ok_or_else(|| bad(cmd, VERTICES_MESSAGE))?;
    if list.is_empty() || list.len() > 1000 {
        return Err(bad(cmd, VERTICES_MESSAGE));
    }
    let vertices = list.iter().map(|v| vec3(v).map(Position).ok_or_else(|| bad(cmd, VERTICES_MESSAGE))).collect::<Result<Vec<_>>>()?;
    let distance = length(s, p, cmd, "distance")?.ok_or_else(|| bad(cmd, "`distance` is required: a length"))?;
    let distance2 = length(s, p, cmd, "distance2")?;
    let distance3 = length(s, p, cmd, "distance3")?;
    let body = match p.get("body") {
        None | Some(Value::Null) => None,
        Some(Value::String(n)) => Some(BodyName(n.clone())),
        Some(_) => return Err(bad(cmd, "`body` must be a body name")),
    };
    super::features::add_feature(s, p, FeatureKind::VertexChamfer { vertices, distance, distance2, distance3, body })
}
