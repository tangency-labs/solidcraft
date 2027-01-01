//! What an operation made of its operands' faces and edges: scx's [`Changes`] in the interface's words.
//!
//! scx tells the changes from the first operand's side: a face or edge with an id of that operand is
//! that one, kept, and a new one names what it came from in either.

use std::collections::{BTreeSet, HashMap};

use scx_brep::{Brep, Changes, EdgeId, EdgeShape, Entity, EntityChanges, FaceId, Origin, Touch, Tracked, VertexId};
use scx_num::budget::{Budget, Stop};
use scx_num::vector3d::Point3;
use solidcraft_kernel_api::history::{Change, EdgeOrigin, FaceOrigin, FaceProv, Side};
use solidcraft_kernel_api::{BackendError, HeldHistory};

use crate::body::ScxBody;
use crate::refusal::fault;

/// How far a place may be from an edge and still lie along it, mm.
const ALONG: f64 = 1e-7;
/// The most work one look at an edge may do, in scx's units.
const LOOK: u64 = 10_000;

/// The history of `made` over `operands`. `own` names where a face comes from that the operation made
/// itself, such as a round from its edge or a wall from the face it is offset from; `None` leaves the
/// face to scx's `changes`, and one that comes from no face of the operands is then an error. A face that comes from one face alone, where another of
/// the result comes from that one too, is a piece of it: also where the other took in more.
pub(crate) fn of(
    made: &ScxBody,
    changes: &Changes,
    operands: &[&ScxBody],
    own: impl Fn(FaceId) -> Option<FaceProv>,
) -> Result<HeldHistory, BackendError> {
    let whence = |&f: &FaceId| own(f).map_or_else(|| face(f, made, changes, operands), Ok);
    let mut provs = made.ids().faces.iter().map(whence).collect::<Result<Vec<_>, _>>()?;
    let mut pieces: HashMap<FaceOrigin, usize> = HashMap::new();
    for origin in provs.iter().flat_map(|prov| &prov.origins) {
        *pieces.entry(*origin).or_default() += 1;
    }
    for prov in &mut provs {
        if let [origin] = prov.origins[..]
            && matches!(prov.change, Change::Kept | Change::Modified)
            && pieces.get(&origin).is_some_and(|n| *n > 1)
        {
            prov.change = Change::Split;
        }
    }
    let edges =
        (0..).zip(&made.ids().edges).map(|(id, &e)| Ok((id, edge(e, made, changes, operands, &provs)?))).collect::<Result<_, BackendError>>()?;
    Ok(HeldHistory { operands: operands.len(), faces: (0..).zip(provs).collect(), edges })
}

/// The operand's face, edge or vertex `origin` names, by the operand's number.
fn named(origin: Origin) -> Option<(usize, Entity)> {
    match origin {
        Origin::Face(f) => Some((0, Entity::Face(f))),
        Origin::Edge(e) => Some((0, Entity::Edge(e))),
        Origin::Vertex(v) => Some((0, Entity::Vertex(v))),
        Origin::Operand(operand, entity) => Some((operand.index(), entity)),
        _ => None,
    }
}

fn number(id: u64) -> Result<usize, BackendError> {
    usize::try_from(id).map_err(|_| fault("history", "a body with too many faces to number"))
}

/// The operands' entities that `id` of the result is, is a piece of, took in or took the place of.
fn sources<I: Tracked>(id: I, changes: &EntityChanges<I>) -> impl Iterator<Item = (usize, Entity)> + '_ {
    let own = changes.origins(id).map_or_else(|| vec![id.origin()], |from| from.iter().copied().collect());
    let merges = changes.merged.iter().filter(move |m| m.survivor == id);
    let absorbed = merges.flat_map(|m| m.absorbed.iter().map(|a| a.origin()).chain(m.taken.iter().copied()));
    let under = changes.coincident.iter().filter(move |k| k.onto == id).map(|k| Origin::Operand(k.operand, k.entity.into()));
    own.into_iter().chain(absorbed).chain(under).filter_map(named)
}

/// Where face `f` of `made` came from: a face of the operands.
fn face(f: FaceId, made: &ScxBody, changes: &Changes, operands: &[&ScxBody]) -> Result<FaceProv, BackendError> {
    let c = &changes.faces;
    let mut origins = BTreeSet::new();
    let mut from = None;
    for (operand, entity) in sources(f, c) {
        if let (Entity::Face(g), Some(body)) = (entity, operands.get(operand)) {
            origins.insert(FaceOrigin::Face { operand, face: number(body.ids().face(g)?)? });
            from = Some((operand, *body, g));
        }
    }
    let Some((operand, body, g)) = from else {
        return Err(fault("history", format_args!("face {} of the result comes from no face of the bodies it was made from", made.ids().face(f)?)));
    };
    let change = if c.merged.iter().any(|m| m.survivor == f) || origins.len() > 1 {
        Change::Merged
    } else if c.origins(f).is_none() && c.touch(f).is_none()
        || c.touch(f) != Some(Touch::Geometry) && same_region((operand, body.brep()), g, made.brep(), f, changes)
    {
        Change::Kept
    } else {
        Change::Modified
    };
    Ok(FaceProv { origins: origins.into_iter().collect(), change })
}

/// Where edge `e` of `made` came from: the edges it is a piece of, or else the two faces it is where
/// they meet (`faces`: where each face of `made` came from).
fn edge(e: EdgeId, made: &ScxBody, changes: &Changes, operands: &[&ScxBody], faces: &[FaceProv]) -> Result<Vec<EdgeOrigin>, BackendError> {
    let mut origins = BTreeSet::new();
    for (operand, entity) in sources(e, &changes.edges) {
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

/// Whether face `new` of `after` bounds what face `old` of the operand `before` did: on the same
/// surface, with every corner it had, and each of its edges along one it had. An edge cut in two by
/// a new corner on it, or replaced by another along it, changes no region. scx has no question for
/// this yet.
fn same_region((operand, before): (usize, &Brep), old: FaceId, after: &Brep, new: FaceId, changes: &Changes) -> bool {
    let (Some(old), Some(new)) = (before.face(old), after.face(new)) else { return false };
    if old.surface() != new.surface() {
        return false;
    }
    let edges = |face: scx_brep::Face<'_>| face.uses().map(|u| u.edge().id()).collect::<BTreeSet<EdgeId>>();
    let (old_edges, new_edges) = (edges(old), edges(new));
    let corners =
        |body: &Brep, edges: &BTreeSet<EdgeId>| edges.iter().filter_map(|&e| body.edge(e)).flat_map(|e| e.ends()).collect::<BTreeSet<VertexId>>();
    let held: BTreeSet<(usize, Entity)> = corners(after, &new_edges).into_iter().flat_map(|v| sources(v, &changes.vertices)).collect();
    if !corners(before, &old_edges).into_iter().all(|v| held.contains(&(operand, Entity::Vertex(v)))) {
        return false;
    }
    let (mut budget, stop) = (Budget::new(LOOK), Stop::new());
    new_edges.iter().all(|&e| {
        let Some(edge) = after.edge(e) else { return false };
        let mut on: Vec<Point3> = edge.ends().into_iter().filter_map(|v| after.vertex(v)).map(|v| v.point()).collect();
        if let EdgeShape::Curve { curve, interval } = edge.shape() {
            on.push(curve.point(0.5 * (interval.min() + interval.max())));
        }
        old_edges.iter().any(|&was| on.iter().all(|&p| scx_bodyq::edge_distance(before, was, p, &mut budget, &stop).is_ok_and(|d| d.mm() <= ALONG)))
    })
}
