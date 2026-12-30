//! Move Edge: a straight edge between two flat faces moved parallel to itself, the faces tilting
//! with it (`solid.move_edge`, #15551).
use serde_json::Value;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::move_edge::MAX_LENGTH;
use solidcraft_doc::{BodyName, FeatureKind, Position};

use super::CommandSpec;
use super::features::{edge_points, point_param, typed_value};
use crate::params::bad;
use crate::schema::features::FeatureResult;
use crate::schema::move_edge::MoveEdgeParams;
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CMD: &str = "solid.move_edge";
const CONTRACT: TypedContract<MoveEdgeParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Move Edge", crate::checked!("solid.move_edge", move_edge))
    .begins_edit()
    .at("SOLID", "MODIFY")
    .icon("move")
    .contract(&CONTRACT)
    .output(output_schema_for::<FeatureResult>)
    .params(concat!(
        "edges: [[x,y,z] point on the edge | {body, index}] (one straight edge between two flat faces); ",
        "translate: [x,y,z] exprs (how far it goes; the part along the edge changes nothing). ",
        "The edge stays parallel to itself: a face whose plane the move leaves tilts about its furthest edge parallel to the moved one, and the faces beside it are extended or trimmed. ",
        "body?: the body the edge is on. ",
        "Refused with the reason: a curved edge, a face that is not flat, a face without an edge parallel to the picked one, a move past that edge, a move that closes another edge. ",
        feature_common_doc!(),
    ))];

fn move_edge(s: &mut Session, p: &Value) -> Result<Value> {
    let picks = edge_points(s, p, CMD)?;
    if picks.points.len() != 1 {
        return Err(bad(CMD, crate::schema::move_edge::ONE_EDGE_MESSAGE));
    }
    let translate = point_param(s, p, "translate", CMD)?.ok_or_else(|| bad(CMD, "`translate` is required: how far the edge goes, [x, y, z]"))?;
    let mut any = false;
    for e in &translate {
        let v = typed_value(&s.doc, e, Kind::Length).map_err(|why| bad(CMD, format!("translate: {why}")))?;
        if v.abs() > MAX_LENGTH {
            return Err(bad(CMD, format!("`translate` can be at most {MAX_LENGTH} mm along each axis")));
        }
        any |= v != 0.0;
    }
    if !any {
        return Err(bad(CMD, "the distance is zero: the edge would stay where it is"));
    }
    let edges = picks.points.into_iter().map(Position).collect();
    super::features::add_feature(s, p, FeatureKind::MoveEdge { edges, translate, body: picks.body.map(BodyName) })
}
