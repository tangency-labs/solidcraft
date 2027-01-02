//! Another kernel's body read from the neutral model.
//!
//! The body read is the one given or it is refused: what scx would leave out, turn over or guess at
//! is an error with its name, since the interface has no other way yet to say so.

use std::collections::{BTreeSet, HashMap};

use scx_brep::{Document, Entity};
use scx_cadir::{Gaps, Kind, key};
use solidcraft_kernel_api::neutral::BodyKind;
use solidcraft_kernel_api::{BackendError, HandedOver, NeutralBody};

use crate::body::ScxBody;
use crate::call::with_cx;
use crate::refusal::{not_asked, sorted};

const WHAT: &str = "read of the neutral model";

/// The body `given` holds: one solid or one sheet.
pub(crate) fn from_neutral(given: &NeutralBody) -> Result<HandedOver<ScxBody>, BackendError> {
    let model = &given.model;
    let kind = match model.bodies.as_slice() {
        [body] => body.kind,
        bodies => return Err(not_asked(WHAT, format_args!("{} bodies were given as one", bodies.len()))),
    };
    let read = with_cx(WHAT, &Document::default(), |cx| scx_cadir::read(model, Gaps::AsWritten, cx).map_err(|e| sorted(WHAT, e.kind(), e.name())))?;
    let body = only(read.bodies, "body")?.outcome.map_err(|e| sorted(WHAT, e.kind(), e.name()))?;
    if body.placement.is_some() {
        return Err(not_asked(WHAT, "the model places the body elsewhere"));
    }
    let region = only(body.regions, "region")?;
    if let Some(refused) = region.refused.first() {
        return Err(sorted(WHAT, refused.cause.kind(), format_args!("face {}: {}", refused.face, refused.cause.name())));
    }
    let read = region.outcome.map_err(|e| sorted(WHAT, e.kind(), e.name()))?;
    if let Some((kind, name)) = read.unread.first() {
        return Err(not_asked(WHAT, format_args!("a wire edge or free vertex lies beside the body's faces: {kind:?} {name}")));
    }
    if let Some(note) = read.notes.first() {
        return Err(BackendError::Invalid(format!("scx {WHAT}: the body can't be read as it is written: {note:?}")));
    }
    if !read.findings.is_clean() {
        let first = read.findings.list.first().map(|f| format!("{f:?}")).or_else(|| read.findings.undecided.first().map(|u| format!("{u:?}")));
        return Err(BackendError::InvalidResult(format!("scx {WHAT}: the body read fails scx's check: {}", first.unwrap_or_default())));
    }
    if kind == BodyKind::Solid && !read.body.regions().any(|r| r.is_solid()) {
        return Err(BackendError::Invalid(format!("scx {WHAT}: a solid was given, and its faces don't close")));
    }

    let keys = read.key_map();
    let held = ScxBody::hold(read.body);
    let ids = held.ids();
    let places: HashMap<&str, usize> = model.faces.iter().enumerate().map(|(i, f)| (f.id.as_str(), i)).collect();
    let faces = pairs(&given.faces, &places, |i| {
        let read = keys.id_of(key::key(Kind::Face, i)).iter();
        read.filter_map(|e| if let Entity::Face(f) = e { Some(ids.face(*f)) } else { None }).collect()
    })?;
    let places: HashMap<&str, usize> = model.edges.iter().enumerate().map(|(i, e)| (e.id.as_str(), i)).collect();
    let edges = pairs(&given.edges, &places, |i| {
        let read = keys.id_of(key::key(Kind::Edge, i)).iter();
        read.filter_map(|e| if let Entity::Edge(e) = e { Some(ids.edge(*e)) } else { None }).collect()
    })?;
    let (made_faces, made_edges) = (unnamed(ids.faces.len(), &faces), unnamed(ids.edges.len(), &edges));
    // scx builds each form of the model as itself, or refuses the body.
    Ok(HandedOver { body: held, faces, edges, made_faces, made_edges, not_kept: Vec::new() })
}

/// The one item of `items`.
fn only<T>(mut items: Vec<T>, what: &str) -> Result<T, BackendError> {
    match (items.pop(), items.len()) {
        (Some(item), 0) => Ok(item),
        (None, _) => Err(BackendError::Invalid(format!("scx {WHAT}: the body has no {what}"))),
        (Some(_), more) => Err(not_asked(WHAT, format_args!("the body has {} {what}s", more + 1))),
    }
}

/// The giver's id of each face or edge with the ids of what it became: `became` for the place in the
/// model (`places`) of the name it was written under.
fn pairs(
    named: &[(u64, String)],
    places: &HashMap<&str, usize>,
    became: impl Fn(usize) -> Result<Vec<u64>, BackendError>,
) -> Result<Vec<(u64, u64)>, BackendError> {
    let mut all = Vec::with_capacity(named.len());
    for (id, name) in named {
        let &place = places.get(name.as_str()).ok_or_else(|| BackendError::Invalid(format!("{WHAT}: nothing in it is named {name}")))?;
        all.extend(became(place)?.into_iter().map(|to| (*id, to)));
    }
    Ok(all)
}

/// The ids below `count` that no pair leads to.
fn unnamed(count: usize, pairs: &[(u64, u64)]) -> Vec<u64> {
    let named: BTreeSet<u64> = pairs.iter().map(|(_, to)| *to).collect();
    (0..).take(count).filter(|id| !named.contains(id)).collect()
}
