//! What a boolean made of its operands' faces and edges: scx's [`Changes`] in the interface's words.
//!
//! scx tells the changes from the first operand's side: a face or edge with an id of that operand is
//! that one, kept, and a new one names what it came from in either.

use std::collections::{BTreeSet, HashMap};

use scx_brep::{Brep, Changes, EdgeId, EdgeShape, Entity, FaceId, Origin, Touch};
use scx_num::budget::{Budget, Stop};
use scx_num::vector3d::Point3;
use solidcraft_kernel_api::history::{Change, EdgeOrigin, FaceOrigin, FaceProv, Side};
use solidcraft_kernel_api::{BackendError, HeldHistory};

use crate::body::ScxBody;

/// How far apart two places may be and still be the same corner, mm.
const SAME_PLACE: f64 = 1e-7;
/// The most work one look at an edge may do, in scx's units.
const LOOK: u64 = 10_000;

/// The history of `made` over `operands`.
pub(crate) fn of(made: &ScxBody, changes: &Changes, operands: [&ScxBody; 2]) -> Result<HeldHistory, BackendError> {
    let mut provs = made.ids().faces.iter().map(|&f| face(f, made, changes, operands)).collect::<Result<Vec<_>, _>>()?;
    let mut pieces: HashMap<FaceOrigin, usize> = HashMap::new();
    for prov in &provs {
        if let [origin] = prov.origins[..] {
            *pieces.entry(origin).or_default() += 1;
        }
    }
    for prov in &mut provs {
        if let [origin] = prov.origins[..]
            && prov.change != Change::Merged
            && pieces.get(&origin).is_some_and(|n| *n > 1)
        {
            prov.change = Change::Split;
        }
    }
    let edges =
        (0..).zip(&made.ids().edges).map(|(id, &e)| Ok((id, edge(e, made, changes, operands, &provs)?))).collect::<Result<_, BackendError>>()?;
    Ok(HeldHistory { operands: operands.len(), faces: (0..).zip(provs).collect(), edges })
}

/// The operand's face or edge `origin` names, by the operand's number.
fn named(origin: Origin) -> Option<(usize, Entity)> {
    match origin {
        Origin::Face(f) => Some((0, Entity::Face(f))),
        Origin::Edge(e) => Some((0, Entity::Edge(e))),
        Origin::Operand(operand, entity) => Some((operand.index(), entity)),
        _ => None,
    }
}

fn number(id: u64) -> Result<usize, BackendError> {
    usize::try_from(id).map_err(|_| BackendError::Failed("scx: a body with too many faces to number".into()))
}

/// Where face `f` of `made` came from. A boolean makes no surface, so it came from somewhere.
fn face(f: FaceId, made: &ScxBody, changes: &Changes, operands: [&ScxBody; 2]) -> Result<FaceProv, BackendError> {
    let c = &changes.faces;
    let own = c.origins(f).map_or_else(|| vec![Origin::Face(f)], |from| from.iter().copied().collect());
    let merges = || c.merged.iter().filter(|m| m.survivor == f);
    let absorbed = merges().flat_map(|m| m.absorbed.iter().map(|&a| Origin::Face(a)).chain(m.taken.iter().copied()));
    let under = c.coincident.iter().filter(|k| k.onto == f).map(|k| Origin::Operand(k.operand, Entity::Face(k.entity)));
    let mut origins = BTreeSet::new();
    let mut from = None;
    for (operand, entity) in own.iter().copied().chain(absorbed).chain(under).filter_map(named) {
        if let (Entity::Face(g), Some(body)) = (entity, operands.get(operand)) {
            origins.insert(FaceOrigin::Face { operand, face: number(body.ids().face(g)?)? });
            from = Some((*body, g));
        }
    }
    let Some((body, g)) = from else {
        return Err(BackendError::Failed(format!("scx: face {} of the result comes from no face of the two bodies", made.ids().face(f)?)));
    };
    let change = if merges().next().is_some() || origins.len() > 1 {
        Change::Merged
    } else if c.origins(f).is_none() && c.touch(f).is_none() || c.touch(f) != Some(Touch::Geometry) && same_region(body.brep(), g, made.brep(), f) {
        Change::Kept
    } else {
        Change::Modified
    };
    Ok(FaceProv { origins: origins.into_iter().collect(), change })
}

/// Where edge `e` of `made` came from: the edges it is a piece of, or else the two faces it is where
/// they meet (`faces`: where each face of `made` came from).
fn edge(e: EdgeId, made: &ScxBody, changes: &Changes, operands: [&ScxBody; 2], faces: &[FaceProv]) -> Result<Vec<EdgeOrigin>, BackendError> {
    let c = &changes.edges;
    let own = c.origins(e).map_or_else(|| vec![Origin::Edge(e)], |from| from.iter().copied().collect());
    let merges = c.merged.iter().filter(|m| m.survivor == e);
    let absorbed = merges.flat_map(|m| m.absorbed.iter().map(|&a| Origin::Edge(a)).chain(m.taken.iter().copied()));
    let under = c.coincident.iter().filter(|k| k.onto == e).map(|k| Origin::Operand(k.operand, Entity::Edge(k.entity)));
    let mut origins = BTreeSet::new();
    for (operand, entity) in own.iter().copied().chain(absorbed).chain(under).filter_map(named) {
        if let (Entity::Edge(from), Some(body)) = (entity, operands.get(operand)) {
            origins.insert(EdgeOrigin::Edge { operand, edge: number(body.ids().edge(from)?)? });
        }
    }
    if origins.is_empty() {
        let mut beside = BTreeSet::new();
        for fin in made.brep().edge(e).into_iter().flat_map(|e| e.fins()) {
            beside.insert(number(made.ids().face(fin.face)?)?);
        }
        let mut sides = beside.iter().map(|&f| faces.get(f).and_then(|prov| Side::new(prov.origins.iter().copied())));
        // Between two pieces of one face it comes from nothing.
        if let (Some(Some(one)), Some(Some(other)), None) = (sides.next(), sides.next(), sides.next())
            && one != other
        {
            origins.insert(EdgeOrigin::meet(one, other));
        }
    }
    Ok(origins.into_iter().collect())
}

/// Whether face `new` of `after` bounds what face `old` of `before` did: on the same surface, with
/// every corner it had, and each of its edges along one it had. An edge cut in two by a new corner on
/// it, or replaced by another along it, changes no region.
fn same_region(before: &Brep, old: FaceId, after: &Brep, new: FaceId) -> bool {
    let (Some(old), Some(new)) = (before.face(old), after.face(new)) else { return false };
    if old.surface() != new.surface() {
        return false;
    }
    let edges = |face: scx_brep::Face<'_>| face.uses().map(|u| u.edge().id()).collect::<BTreeSet<EdgeId>>();
    let (old_edges, new_edges) = (edges(old), edges(new));
    let corners = |body: &Brep, edges: &BTreeSet<EdgeId>| -> Vec<Point3> {
        edges.iter().filter_map(|&e| body.edge(e)).flat_map(|e| e.ends()).filter_map(|v| body.vertex(v)).map(|v| v.point()).collect()
    };
    let new_corners = corners(after, &new_edges);
    if !corners(before, &old_edges).iter().all(|p| new_corners.iter().any(|q| p.distance(*q) <= SAME_PLACE)) {
        return false;
    }
    let (mut budget, stop) = (Budget::new(LOOK), Stop::new());
    new_edges.iter().all(|&e| {
        let Some(edge) = after.edge(e) else { return false };
        let mut on: Vec<Point3> = edge.ends().into_iter().filter_map(|v| after.vertex(v)).map(|v| v.point()).collect();
        if let EdgeShape::Curve { curve, interval } = edge.shape() {
            on.push(curve.point(0.5 * (interval.min() + interval.max())));
        }
        old_edges
            .iter()
            .any(|&was| on.iter().all(|&p| scx_bodyq::edge_distance(before, was, p, &mut budget, &stop).is_ok_and(|d| d.mm() <= SAME_PLACE)))
    })
}
