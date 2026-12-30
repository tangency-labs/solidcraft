//! Move Edge (#15551): a straight edge between two flat faces moved parallel to itself. The faces
//! whose plane the move leaves tilt about their furthest edge parallel to the picked one
//! ([`cad_geom::edge_move`]), one after the other, each as a Move Face turn; the kernel extends or
//! trims their neighbours. The other faces stay where they are.

use std::collections::BTreeMap;

use cad_geom::edge_move::{EdgeFace, Refusal, Tilt, plan};
use cad_values::Vec3;
use solidcraft_kernel as kernel;

use crate::eval::{MovedBy, blend_edges_on, bodies_placed_before, body_at, tilt_face, val};
use crate::expr::{Kind, Value};
use crate::{DocError, FeatureKind, ModelBody, ModelState, Result};

/// The largest distance along each axis (mm), as the command takes it.
pub const MAX_LENGTH: f64 = 1e6;

fn refused(why: impl std::fmt::Display) -> DocError {
    DocError::Invalid(format!("Move Edge: {why}"))
}

/// Move the edge of feature `by.f` in `st`.
pub(crate) fn evaluate(by: MovedBy<'_>, vals: &BTreeMap<String, Value>, st: &mut ModelState, warning: &mut Option<String>) -> Result<()> {
    let (doc, f) = (by.doc, by.f);
    let FeatureKind::MoveEdge { edges, translate, body } = &f.kind else {
        return Err(DocError::Invalid("not a Move Edge".into()));
    };
    let [x, y, z] = translate;
    let by_how_much = Vec3::new(val(vals, x, Kind::Length)?, val(vals, y, Kind::Length)?, val(vals, z, Kind::Length)?);
    let [picked] = edges.as_slice() else { return Err(refused("pick one edge")) };
    let i = body_at(st, body, &[picked.0])?;
    let Some(before) = st.bodies.get(i).cloned() else { return Err(refused("its body is no longer in the model")) };
    if before.body.is_mesh() {
        return Err(refused(format!("{} is a mesh body, and a solid is needed", before.name)));
    }
    // The edge by its name first, as a fillet finds its edges after earlier steps change.
    let placed = bodies_placed_before(doc, f, &before);
    let sole_solid = st.bodies.iter().filter(|b| !b.body.is_mesh()).count() == 1;
    let found = blend_edges_on(doc, &before, f, edges, &[0], placed, sole_solid, false)?;
    let Some((_, at)) = found.points.first().copied() else {
        return Err(refused("the picked edge is gone: pick it again"));
    };
    let edge = kernel::blend_edges(&before.body, &[at])?.first().copied().ok_or_else(|| refused("the picked edge is gone: pick it again"))?;
    let tilts = tilts(&before, edge, by_how_much)?;
    let Some(owner) = st.bodies.get_mut(i) else { return Err(refused("its body is no longer in the model")) };
    for (k, tilt) in tilts.iter().enumerate() {
        tilt_face(by, owner, (k > 0).then_some(&before), tilt.on_face, tilt.hinge, tilt.axis, tilt.angle)?;
    }
    if found.warning.is_some() {
        *warning = found.warning;
    }
    Ok(())
}

/// How the two flat faces at the straight edge `edge` of `mb` tilt to move it by `by`.
fn tilts(mb: &ModelBody, edge: usize, by: Vec3) -> Result<Vec<Tilt>> {
    let q = kernel::query::Query::of(&mb.body);
    let line = ends(&q, edge).ok_or_else(|| refused("only a straight edge can be moved"))?;
    let [a, b] = q.edge_faces(edge)[..] else { return Err(refused("the edge has to lie between two faces")) };
    if a == b {
        return Err(refused("the edge has to lie between two faces"));
    }
    let face = |f: usize| -> Result<EdgeFace> {
        let Some(kernel::FaceSurface::Plane { normal, .. }) = kernel::face_surface(&mb.body, f) else {
            return Err(refused("both faces at the edge have to be flat. Beside a round, delete the round first or move the face"));
        };
        let lines = kernel::face_edge_indices(&mb.body, f).into_iter().filter_map(|e| ends(&q, e)).collect();
        Ok(EdgeFace { face: f, normal: normal.vec(), lines })
    };
    plan(line, &[face(a)?, face(b)?], by).map_err(|why| {
        refused(match why {
            Refusal::BadInput => "the distance must be a number".to_owned(),
            Refusal::AlongItself => "the distance has to lead away from the edge, not along it".to_owned(),
            Refusal::NoHinge { .. } => "a face at the edge has no other edge parallel to it to turn about".to_owned(),
            Refusal::PastHinge { hinge, .. } => {
                format!("the edge would pass the opposite edge of its face at [{:.3}, {:.3}, {:.3}]", hinge.x, hinge.y, hinge.z)
            }
        })
    })
}

/// The ends of edge `e` where it is a straight line.
fn ends(q: &kernel::query::Query<'_>, e: usize) -> Option<[Vec3; 2]> {
    if !q.edge_is_line(e) {
        return None;
    }
    let [from, to] = q.edge_interval(e)?;
    Some([q.edge_at(e, from)?.0, q.edge_at(e, to)?.0])
}
