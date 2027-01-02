//! What an operation made of its operands' faces and edges: scx's [`Changes`] in the interface's words.
//!
//! scx tells the changes from the first operand's side: a face or edge with an id of that operand is
//! that one, kept, and a new one names what it came from in either.

use std::collections::{BTreeSet, HashMap};

use scx_brep::{Brep, Changes, Document, EdgeId, EdgeShape, Entity, EntityChanges, FaceId, Origin, Touch, Tracked, VertexId};
use scx_num::budget::{Budget, Stop};
use scx_num::vector3d::Point3;
use solidcraft_kernel_api::history::{Change, EdgeOrigin, FaceOrigin, FaceProv, Side};
use solidcraft_kernel_api::{BackendError, HeldHistory};

use crate::body::ScxBody;
use crate::call::with_cx;
use crate::refusal::fault;

/// How far a place may be from an edge and still lie along it, mm.
const ALONG: f64 = 1e-7;
/// The most work the look for one edge's place among a face's old ones may do, in scx's units.
const LOOK: u64 = 100_000;

/// The history of `made` over `operands`, as scx's `changes` tell it: a face comes from the faces it is
/// part of, from the edge or edges it was made along (a round), from the face it is an offset of (a
/// wall), and one made at a corner from the edges there. A face that comes from one face alone, where
/// another of the result comes from that one too, is a piece of it: also where the other took in more.
///
/// `own` is asked first, for a face of which the operation knows better; `None` leaves it to scx, and
/// one that scx names no origin of is then an error.
///
/// For an operation in steps, `changes` are those of all steps as one: by `scx_brep::op::Done::then`
/// where every step works on the one body, and by [`Changes::join`] where a step brings in another
/// ([`Changes::then`] would forget the face of it that lies flush on one an earlier step made). `own`
/// has to name what a later step made along an edge that an earlier one made: the operands have no
/// such edge.
pub(crate) fn of(
    made: &ScxBody,
    changes: &Changes,
    operands: &[&ScxBody],
    own: impl Fn(FaceId) -> Option<FaceProv>,
) -> Result<HeldHistory, BackendError> {
    with_cx("history", &Document::default(), |cx| told(made, changes, operands, own, cx.stop))
}

/// [`of`], its look at the faces' regions ended by `stop`.
pub(crate) fn told(
    made: &ScxBody,
    changes: &Changes,
    operands: &[&ScxBody],
    own: impl Fn(FaceId) -> Option<FaceProv>,
    stop: &Stop,
) -> Result<HeldHistory, BackendError> {
    let whence = |&f: &FaceId| own(f).map_or_else(|| face(f, made, changes, operands, stop), Ok);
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

/// What scx says `id` of the result is, comes from, took in or took the place of.
fn said<I: Tracked>(id: I, changes: &EntityChanges<I>) -> impl Iterator<Item = Origin> + '_ {
    let own = changes.origins(id).map_or_else(|| vec![id.origin()], |from| from.iter().copied().collect());
    let merges = changes.merged.iter().filter(move |m| m.survivor == id);
    let absorbed = merges.flat_map(|m| m.absorbed.iter().map(|a| a.origin()).chain(m.taken.iter().copied()));
    let under = changes.coincident.iter().filter(move |k| k.onto == id).map(|k| Origin::Operand(k.operand, k.entity.into()));
    own.into_iter().chain(absorbed).chain(under)
}

/// The operands' entities that `id` of the result is, is a piece of, took in or took the place of.
fn sources<I: Tracked>(id: I, changes: &EntityChanges<I>) -> impl Iterator<Item = (usize, Entity)> + '_ {
    said(id, changes).filter_map(named)
}

/// The edges at corner `v` of operand `operand` that the operation made a face along, or all of them
/// where it made none: what a face made at that corner stands in place of.
fn edges_at(v: VertexId, operand: usize, body: &Brep, changes: &EntityChanges<FaceId>) -> Vec<EdgeId> {
    let Some(corner) = body.vertex(v) else { return Vec::new() };
    let all: Vec<EdgeId> = corner.edges().filter(|e| !matches!(e.shape(), EdgeShape::Collapsed)).map(|e| e.id()).collect();
    let made = |e: &EdgeId| changes.created.iter().any(|(_, from)| from.iter().any(|&o| named(o) == Some((operand, Entity::Edge(*e)))));
    let along: Vec<EdgeId> = all.iter().copied().filter(made).collect();
    if along.is_empty() { all } else { along }
}

/// The edges of `made` that are, or are pieces of, an edge its operands were split along on purpose.
pub(crate) fn split_lines(made: &ScxBody, changes: &Changes, operands: &[&ScxBody]) -> BTreeSet<EdgeId> {
    let split = |(operand, entity)| match entity {
        Entity::Edge(e) => operands.get(operand).is_some_and(|body: &&ScxBody| body.split_lines().contains(&e)),
        _ => false,
    };
    made.ids().edges.iter().copied().filter(|&e| sources(e, &changes.edges).any(split)).collect()
}

/// Where face `f` of `made` came from.
fn face(f: FaceId, made: &ScxBody, changes: &Changes, operands: &[&ScxBody], stop: &Stop) -> Result<FaceProv, BackendError> {
    let c = &changes.faces;
    let mut origins = BTreeSet::new();
    let mut from = None;
    let mut parts = 0;
    for origin in said(f, c) {
        let (offset, whence) = if let Origin::Offset(entity) = origin { (true, Some((0, entity))) } else { (false, named(origin)) };
        let Some((operand, entity)) = whence else { continue };
        let Some(body) = operands.get(operand) else { continue };
        let along = |e: EdgeId| Ok::<_, BackendError>(FaceOrigin::Edge { operand, edge: number(body.ids().edge(e)?)? });
        match entity {
            Entity::Face(g) if offset => {
                origins.insert(FaceOrigin::Offset { operand, face: number(body.ids().face(g)?)? });
            }
            Entity::Face(g) => {
                parts += usize::from(origins.insert(FaceOrigin::Face { operand, face: number(body.ids().face(g)?)? }));
                from = Some((operand, *body, g));
            }
            Entity::Edge(e) => {
                origins.insert(along(e)?);
            }
            Entity::Vertex(v) => {
                for e in edges_at(v, operand, body.brep(), c) {
                    origins.insert(along(e)?);
                }
            }
            _ => {}
        }
    }
    if origins.is_empty() {
        return Err(fault("history", format_args!("face {} of the result comes from nothing of the bodies it was made from", made.ids().face(f)?)));
    }
    let Some((operand, body, g)) = from else {
        return Ok(FaceProv { origins: origins.into_iter().collect(), change: Change::Generated });
    };
    let change = if c.merged.iter().any(|m| m.survivor == f) || parts > 1 {
        Change::Merged
    } else if c.origins(f).is_none() && c.touch(f).is_none()
        || c.touch(f) != Some(Touch::Geometry) && same_region((operand, body.brep()), g, made.brep(), f, changes, stop)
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
/// surface, with every corner it had, by its name or at its place, and each of its edges along one it
/// had. An edge cut in two by a new corner on it, or replaced by another along it, changes no region.
/// scx has no question for this yet.
fn same_region((operand, before): (usize, &Brep), old: FaceId, after: &Brep, new: FaceId, changes: &Changes, stop: &Stop) -> bool {
    let (Some(old), Some(new)) = (before.face(old), after.face(new)) else { return false };
    if old.surface() != new.surface() {
        return false;
    }
    let edges = |face: scx_brep::Face<'_>| face.uses().map(|u| u.edge().id()).collect::<BTreeSet<EdgeId>>();
    let (old_edges, new_edges) = (edges(old), edges(new));
    let corners =
        |body: &Brep, edges: &BTreeSet<EdgeId>| edges.iter().filter_map(|&e| body.edge(e)).flat_map(|e| e.ends()).collect::<BTreeSet<VertexId>>();
    let had = corners(before, &old_edges);
    let (mut held, mut others) = (BTreeSet::new(), Vec::new());
    for v in corners(after, &new_edges) {
        let own = |(of, whence)| match whence {
            Entity::Vertex(was) if of == operand && had.contains(&was) => Some(was),
            _ => None,
        };
        let names: Vec<VertexId> = sources(v, &changes.vertices).filter_map(own).collect();
        if names.is_empty() {
            others.extend(after.vertex(v).map(|v| v.point()));
        }
        held.extend(names);
    }
    // scx can make a corner anew where it was and name another for it, as where two chamfers meet.
    let lost = had.difference(&held).filter_map(|&v| before.vertex(v)).map(|v| v.point()).collect();
    if !at_their_places(lost, others, stop) {
        return false;
    }
    let c = &changes.edges;
    new_edges.iter().all(|&e| {
        // The first operand's ids live on in the result. Another's can only be the same by chance.
        if operand == 0 && old_edges.contains(&e) && c.origins(e).is_none() && c.touch(e).is_none() {
            return true;
        }
        let Some(edge) = after.edge(e) else { return false };
        let mut on: Vec<Point3> = edge.ends().into_iter().filter_map(|v| after.vertex(v)).map(|v| v.point()).collect();
        if let EdgeShape::Curve { curve, interval } = edge.shape() {
            on.push(curve.point(0.5 * (interval.min() + interval.max())));
        }
        let mut budget = Budget::new(LOOK);
        // scx measures a straight edge without a look at the stop.
        let mut along = |was: EdgeId| {
            !stop.is_set() && on.iter().all(|&p| scx_bodyq::edge_distance(before, was, p, &mut budget, stop).is_ok_and(|d| d.mm() <= ALONG))
        };
        // Those it comes from first: all the others only where none of them is it.
        let mut from = sources(e, c).filter_map(|(of, whence)| match whence {
            Entity::Edge(was) if of == operand && old_edges.contains(&was) => Some(was),
            _ => None,
        });
        from.any(&mut along) || old_edges.iter().copied().any(along)
    })
}

/// Whether each of `lost` has a corner of its own among `others` at its place. One is not enough for
/// two: where a hole touched the border of its face, the border's corner would hide that the hole is gone.
pub(crate) fn at_their_places(lost: Vec<Point3>, mut others: Vec<Point3>, stop: &Stop) -> bool {
    for p in lost {
        let Some(at) = others.iter().position(|q| q.closer_than(ALONG, p)).filter(|_| !stop.is_set()) else { return false };
        others.swap_remove(at);
    }
    true
}
